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
      "GET /releases/tags/v1")
        [[ ! -f "$fixture/denied" ]] || die "fixture: read denied"
        cat "$fixture/release" ;;
      "POST /releases")
        jq -e '.name == "v1" and (.body | contains("Latest stable release") and contains("v1/JarvisLine-macOS.dmg") and contains("<details>"))' <<< "$3" >/dev/null || die "Missing release summary"
        jq -e --arg sha "$commit" '.target_commitish == $sha and .tag_name == "v1"' <<< "$3" >/dev/null
        echo create >> "$fixture/writes"
        echo '{"id":7,"tag_name":"v1"}' | tee "$fixture/release" ;;
      "GET /releases/7/assets?per_page=100&page=1") cat "$fixture/assets" ;;
      "UPLOAD /releases/7/assets?name="*)
        local name=${path##*=} hash
        echo "upload $name" >> "$fixture/writes"
        [[ ! -f "$fixture/racing" ]] || die "fixture: name already taken"
        hash=$(sha256sum "$3")
        jq --arg name "$name" --arg d "sha256:${hash%% *}" \
          '. + [{name:$name,digest:$d,state:"uploaded"}]' "$fixture/assets" > "$fixture/next"
        mv "$fixture/next" "$fixture/assets"
        if [[ -f "$fixture/move" ]]; then git tag -f v1 HEAD^ >/dev/null; fi
        jq 'last' "$fixture/assets" ;;
      *) die "unexpected fixture request: $method $path" ;;
    esac
  }
  publish "$commit" "$fixture/files"
  exit
fi

source "$here/release.sh"
(
  GITHUB_REPOSITORY=fixture/example GH_TOKEN=unused
  curl() { printf '%s\n%s' "$body_fixture" "$status_fixture"; }
  body_fixture='{}' status_fixture=404
  [[ $(api GET /releases/tags/v1) == null ]]
  for status_fixture in 302 403 429 500; do
    if (api GET /releases/tags/v1); then exit 1; fi
  done
  status_fixture=200 body_fixture=null
  if (api GET /releases/tags/v1); then exit 1; fi
)
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
export fixture GITHUB_REF=refs/tags/v1 GITHUB_REF_NAME=v1 GITHUB_REPOSITORY=fixture/example GIT_ALLOW_PROTOCOL=file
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
git tag -a v1 -m fixture
PUSH_AFTER=$(git rev-parse refs/tags/v1)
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
[[ $(cat "$fixture/writes") == $'create\nupload one\nupload two' ]]
: > "$fixture/writes"
attempt
[[ ! -s "$fixture/writes" ]]
jq -n --arg sha "$(git rev-parse HEAD^)" '{id:7,tag_name:"v1",target_commitish:$sha}' > "$fixture/release"
reject
[[ ! -s "$fixture/writes" ]]
echo '{"id":7,"tag_name":"v1","target_commitish":"main"}' > "$fixture/release"
git tag -f v1 "$commit" >/dev/null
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
git tag -d v1 >/dev/null
reject
[[ ! -s "$fixture/writes" ]]
echo "Offline release checks passed."
