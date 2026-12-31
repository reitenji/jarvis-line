#!/usr/bin/env bash
set -euo pipefail

die() { echo "$*" >&2; exit 1; }

verified_commit() {
  local head oid peeled
  [[ "$GITHUB_REF" == "refs/tags/$GITHUB_REF_NAME" && "$GITHUB_REF_NAME" =~ ^(macos|windows|linux)-v[0-9]+[.][0-9]+[.][0-9]+$ ]] || die "Not a release tag"
  head=$(git rev-parse --verify 'HEAD^{commit}') || die "Missing checkout"
  for oid in "$GITHUB_SHA" "$PUSH_AFTER"; do
    [[ "$oid" =~ ^[0-9a-f]{40}$ ]] || die "Invalid event object ID"
    peeled=$(git rev-parse --verify "$oid^{commit}") || die "Missing event commit"
    [[ "$peeled" == "$head" ]] || die "Checkout does not match push event"
  done
  peeled=$(git rev-parse --verify "$GITHUB_REF^{commit}") || die "Missing local tag"
  [[ "$peeled" == "$head" ]] || die "Local tag does not match push event"
  git merge-base --is-ancestor "$head" refs/remotes/origin/main || die "Release commit is not on main"
  printf '%s\n' "$head"
}

check_remote_tag() {
  local expected=$1 actual
  actual=$(git ls-remote --exit-code origin "$GITHUB_REF" "$GITHUB_REF^{}" |
    awk -v ref="$GITHUB_REF" '$2 == ref {raw=$1} $2 == ref "^{}" {peeled=$1}
      END {if (!raw) exit 1; print peeled ? peeled : raw}') || die "Cannot resolve remote tag"
  [[ "$actual" == "$expected" ]] || die "Remote tag no longer matches verified commit"
}

# No redirects or automatic retries on writes. Only a tag lookup may return absence.
api() {
  local method=$1 path=$2 url="https://api.github.com/repos/$GITHUB_REPOSITORY" result status
  local -a args=(-H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json')
  if [[ "$method" == UPLOAD ]]; then
    url="https://uploads.github.com/repos/$GITHUB_REPOSITORY"
    method=POST
    args+=(-H 'Content-Type: application/octet-stream' --upload-file "$3")
  elif [[ "$method" == POST || "$method" == PATCH ]]; then
    args+=(-H 'Content-Type: application/json' --data-binary "$3")
  fi
  result=$(curl --disable -sS -X "$method" "${args[@]}" -w '\n%{http_code}' "$url$path") || die "Release request failed: $method $path"
  status=${result##*$'\n'}
  if [[ "$status" == 404 && "$method" == GET && "$path" == /releases/tags/* ]]; then
    echo null
  elif [[ "$status" == 2[0-9][0-9] ]]; then
    local body=${result%$'\n'*}
    if [[ "$path" == /releases/tags/* ]]; then
      jq -es 'length == 1 and (first | type == "object")' <<< "$body" >/dev/null || die "Invalid release lookup response"
    fi
    printf '%s\n' "$body"
  else
    die "Release request rejected: $method $path (HTTP $status)"
  fi
}

release_id() {
  # A branch-valued creation hint is not tag evidence; reject a contradictory pinned SHA.
  jq -er --arg tag "$GITHUB_REF_NAME" --arg sha "$1" '
    select(.tag_name == $tag) | select(
      ((.target_commitish // "") | test("^[0-9a-fA-F]{40}$") | not)
      or (.target_commitish | ascii_downcase) == $sha
    ) | .id | numbers | select(. > 0)'
}

asset_snapshot() {
  local id=$1 page=1 records count
  while :; do
    records=$(api GET "/releases/$id/assets?per_page=100&page=$page") || return 1
    count=$(jq -ers 'select(length == 1) | first | arrays | length' <<< "$records") || return 1
    printf '%s\n' "$records"
    [[ "$count" == 100 ]] || break
    page=$((page + 1))
  done | jq -sc 'add'
}

asset_state() {
  jq -er --arg name "$1" --arg digest "sha256:$2" '
    map(select(.name == $name)) |
    if length == 0 then "missing"
    elif length == 1 and .[0].state == "uploaded" and .[0].digest == $digest then "identical"
    else error("Conflicting or unverifiable release asset: " + $name) end'
}

release_notes() {
  local tag=$GITHUB_REF_NAME repo="https://github.com/$GITHUB_REPOSITORY"
  local url="$repo/releases/download/$tag"
  case "$tag" in
    macos-v*)
      echo "[**Download for Apple silicon**]($url/JarvisLine-macOS.dmg)"
      echo
      echo "Upgrading from 1.4 or earlier? Stop listening, quit Jarvis Line, then replace the app in Applications using this DMG. This is the first release on the independent Mac channel. The app is ad-hoc signed and not notarized."
      ;;
    windows-v*) echo "[**Windows installer**]($url/JarvisLine-Windows-x64-Setup.msi) · [Portable ZIP]($url/JarvisLine-windows-x86_64.zip)" ;;
    linux-v*) echo "[**Linux x64**]($url/JarvisLine-linux-x86_64.tar.gz) · [Linux ARM64]($url/JarvisLine-linux-aarch64.tar.gz)" ;;
    *) die "Unknown platform" ;;
  esac
  echo
  echo "[Changes]($repo/blob/$tag/CHANGELOG.md) · [Checksums]($url/SHA256SUMS) · [Native SBOM]($url/jarvis-line.spdx.json)"
}

publish() {
  local expected=$1 dir=$2 lookup release id file name sum snapshot state i
  local -a files sums missing
  [[ "$expected" =~ ^[0-9a-f]{40}$ ]] || die "Invalid verified commit"
  [[ $(git rev-parse --verify 'HEAD^{commit}') == "$expected" ]] || die "Publish checkout does not match verification"
  files=("$dir"/*)
  sums=()
  missing=()
  for file in "${files[@]}"; do
    [[ -f "$file" && ! -L "$file" && ${file##*/} =~ ^[A-Za-z0-9._-]+$ ]] || die "Invalid release input"
    sum=$(sha256sum -- "$file")
    sums+=("${sum%% *}")
  done
  lookup="/releases/tags/$(jq -nr --arg tag "$GITHUB_REF_NAME" '$tag|@uri')"
  check_remote_tag "$expected"
  release=$(api GET "$lookup")
  if [[ "$release" == null ]]; then
    local body
    body=$(jq -nc --arg t "$GITHUB_REF_NAME" --arg sha "$expected" --arg notes "$(release_notes)" \
      '{tag_name:$t,name:$t,target_commitish:$sha,body:$notes,draft:true,prerelease:false,make_latest:"false"}')
    check_remote_tag "$expected"
    release=$(api POST /releases "$body")
  fi
  id=$(release_id "$expected" <<< "$release") || die "Unexpected release identity"
  if [[ $(jq -r .draft <<< "$release") == true ]]; then
    lookup="/releases/$id"
  fi
  snapshot=$(asset_snapshot "$id")
  for i in "${!files[@]}"; do
    state=$(asset_state "${files[i]##*/}" "${sums[i]}" <<< "$snapshot")
    if [[ "$state" == missing ]]; then missing+=("$i"); fi
  done
  # Use the stable release ID for create-only uploads; a competing create must fail.
  for i in ${missing[@]+"${missing[@]}"}; do
    file=${files[i]}
    name=${file##*/}
    [[ $(api GET "$lookup" | release_id "$expected") == "$id" ]] || die "Release changed"
    check_remote_tag "$expected"
    api UPLOAD "/releases/$id/assets?name=$name" "$file" >/dev/null
  done
  snapshot=$(asset_snapshot "$id")
  for i in "${!files[@]}"; do
    [[ $(asset_state "${files[i]##*/}" "${sums[i]}" <<< "$snapshot") == identical ]] || die "Final asset check failed"
  done
  [[ $(api GET "$lookup" | release_id "$expected") == "$id" ]] || die "Release changed"
  check_remote_tag "$expected"
  if [[ "$lookup" == "/releases/$id" ]]; then
    [[ $(jq length <<< "$snapshot") == "${#files[@]}" ]] || die "Unexpected draft assets"
    release=$(api PATCH "$lookup" '{"draft":false,"prerelease":false,"make_latest":"false"}')
    [[ $(release_id "$expected" <<< "$release") == "$id" ]] && jq -e '.draft == false and .prerelease == false' <<< "$release" >/dev/null || die "Publication failed"
  fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  case "$1" in
    verify) verified_commit ;;
    publish) publish "$2" "$3" ;;
    *) die "Unknown release operation" ;;
  esac
fi
