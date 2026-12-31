#!/usr/bin/env bash
# Offline: real temporary Git refs, tiny text assets, and a file-backed API fixture.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${1:-} == attempt ]]; then
  source "$here/release.sh"
  cd "$fixture/repo"
  api() {
    local method=$1 path=$2
    case "$method $path" in
      "GET /releases/tags/macos-v1.5.0")
        [[ ! -f "$fixture/denied" ]] || die "fixture: read denied"
        cat "$fixture/release" ;;
      "POST /releases")
        jq -e '.name == "macos-v1.5.0" and .draft and .make_latest == "false" and (.body | contains("macos-v1.5.0/JarvisLine-macOS.dmg") and (contains(".msi")|not))' <<< "$3" >/dev/null || die "Missing release summary"
        jq -e --arg sha "$commit" '.target_commitish == $sha and .tag_name == "macos-v1.5.0"' <<< "$3" >/dev/null
        echo create >> "$fixture/writes"
        echo '{"id":7,"tag_name":"macos-v1.5.0","draft":true}' | tee "$fixture/release" ;;
      "GET /releases/7") cat "$fixture/release" ;;
      "PATCH /releases/7")
        jq -e '.draft == false and .prerelease == false and .make_latest == "false"' <<< "$3" >/dev/null
        echo publish >> "$fixture/writes"
        echo '{"id":7,"tag_name":"macos-v1.5.0","draft":false,"prerelease":false}' | tee "$fixture/release" ;;
      "GET /releases/7/assets?per_page=100&page=1") cat "$fixture/assets" ;;
      "UPLOAD /releases/7/assets?name="*)
        local name=${path##*=} hash
        echo "upload $name" >> "$fixture/writes"
        [[ ! -f "$fixture/racing" ]] || die "fixture: name already taken"
        hash=$(sha256sum "$3")
        jq --arg name "$name" --arg d "sha256:${hash%% *}" \
          '. + [{name:$name,digest:$d,state:"uploaded"}]' "$fixture/assets" > "$fixture/next"
        mv "$fixture/next" "$fixture/assets"
        if [[ -f "$fixture/move" ]]; then git tag -f macos-v1.5.0 HEAD^ >/dev/null; fi
        jq 'last' "$fixture/assets" ;;
      *) die "unexpected fixture request: $method $path" ;;
    esac
  }
  publish "$commit" "$fixture/files"
  exit
fi

source "$here/release.sh"
(
  export GITHUB_REPOSITORY=fixture/example
  GITHUB_REF_NAME=windows-v1.5.0
  [[ $(release_notes) == *".msi"* && $(release_notes) != *".dmg"* ]]
  GITHUB_REF_NAME=linux-v1.5.0
  [[ $(release_notes) == *".tar.gz"* && $(release_notes) != *".msi"* ]]
)
(
  GITHUB_REPOSITORY=fixture/example GH_TOKEN=unused
  curl() { printf '%s\n%s' "$body_fixture" "$status_fixture"; }
  body_fixture='{}' status_fixture=404
  [[ $(api GET /releases/tags/macos-v1.5.0) == null ]]
  for status_fixture in 302 403 429 500; do
    if (api GET /releases/tags/macos-v1.5.0); then exit 1; fi
  done
  # Exercise the HTTP adapter as well as the higher-level draft fixture.
  (
    payload='{"draft":false,"prerelease":false,"make_latest":"false"}'
    curl() {
      [[ " $* " == *" -X PATCH "*" --data-binary $payload "* ]] || return 1
      printf '{}\n200'
    }
    api PATCH /releases/7 "$payload" >/dev/null
  )
  status_fixture=200 body_fixture=null
  if (api GET /releases/tags/macos-v1.5.0); then exit 1; fi
)
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
export fixture GITHUB_REF=refs/tags/macos-v1.5.0 GITHUB_REF_NAME=macos-v1.5.0 GITHUB_REPOSITORY=fixture/example GIT_ALLOW_PROTOCOL=file
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
git init -q --template= "$fixture/repo"
cd "$fixture/repo"
git config user.name Fixture
git config user.email fixture@example.invalid
git commit -q --allow-empty -m first
git commit -q --allow-empty -m second
commit=$(git rev-parse HEAD)
git remote add origin "$fixture/repo"
export commit GITHUB_SHA="$commit" PUSH_AFTER="$commit"
git update-ref refs/remotes/origin/main "$commit"
git tag -a macos-v1.5.0 -m fixture
PUSH_AFTER=$(git rev-parse refs/tags/macos-v1.5.0)
[[ $(verified_commit) == "$commit" ]]
if (PUSH_AFTER=$(git rev-parse HEAD^) && verified_commit); then exit 1; fi
mkdir "$fixture/files"
printf one > "$fixture/files/one"
printf two > "$fixture/files/two"
echo null > "$fixture/release"
echo '[]' > "$fixture/assets"
: > "$fixture/writes"
attempt() { bash "$here/test-release.sh" attempt; }
reject() { if attempt; then echo "expected rejection" >&2; exit 1; fi; }
attempt
[[ $(cat "$fixture/writes") == $'create\nupload one\nupload two\npublish' ]]
: > "$fixture/writes"
attempt
[[ ! -s "$fixture/writes" ]]
jq -n --arg sha "$(git rev-parse HEAD^)" '{id:7,tag_name:"macos-v1.5.0",target_commitish:$sha}' > "$fixture/release"
reject
[[ ! -s "$fixture/writes" ]]
echo '{"id":7,"tag_name":"macos-v1.5.0","target_commitish":"main"}' > "$fixture/release"
git tag -f macos-v1.5.0 "$commit" >/dev/null
PUSH_AFTER=$commit
[[ $(verified_commit) == "$commit" ]]
jq '[first]' "$fixture/assets" > "$fixture/next"
mv "$fixture/next" "$fixture/assets"
attempt
[[ $(cat "$fixture/writes") == 'upload two' ]]
: > "$fixture/writes"
for digest in '"sha256:different"' null; do
  jq --argjson d "$digest" '[last | .digest=$d]' "$fixture/assets" > "$fixture/next"
  mv "$fixture/next" "$fixture/assets"
  reject
  [[ ! -s "$fixture/writes" ]]
done
echo '[]' > "$fixture/assets"
touch "$fixture/denied"
reject
[[ ! -s "$fixture/writes" ]]
rm "$fixture/denied"
touch "$fixture/racing"
reject
[[ $(cat "$fixture/writes") == 'upload one' ]]
rm "$fixture/racing"
: > "$fixture/writes"
touch "$fixture/move"
reject
[[ $(cat "$fixture/writes") == 'upload one' ]]
: > "$fixture/writes"
echo null > "$fixture/release"
reject
[[ ! -s "$fixture/writes" ]]
git tag -d macos-v1.5.0 >/dev/null
reject
[[ ! -s "$fixture/writes" ]]
echo "Offline release checks passed."
