#!/usr/bin/env bash
set -euo pipefail
runtime="${1:?runtime directory required}"; cache="${2:?cache directory required}"
version=1.23.2
case "$(uname -m)" in
  arm64)
    ort_arch=arm64; ort_sha=b4d513ab2b26f088c66891dbbc1408166708773d7cc4163de7bdca0e9bbb7856
    wheel=espeakng_loader-0.2.4-py3-none-macosx_11_0_arm64.whl
    wheel_url="https://files.pythonhosted.org/packages/a8/26/258c0cd43b9bc1043301c5f61767d6a6c3b679df82790c9cb43a3277b865/$wheel"
    wheel_sha=d27cdca31112226e7299d8562e889d3e38a1e48055c9ee381b45d669072ee59f ;;
  x86_64)
    ort_arch=x86_64; ort_sha=d10359e16347b57d9959f7e80a225a5b4a66ed7d7e007274a15cae86836485a6
    wheel=espeakng_loader-0.2.4-py3-none-macosx_10_12_x86_64.whl
    wheel_url="https://files.pythonhosted.org/packages/f8/92/f44ed7f531143c3c6c97d56e2b0f9be8728dc05e18b96d46eb539230ed46/$wheel"
    wheel_sha=b77477ae2ddf62a748e04e49714eabb2f3a24f344166200b00539083bd669904 ;;
  *) exit 1 ;;
esac
mkdir -p "$cache" "$runtime/lib" "$runtime/share" "$runtime/licenses/onnxruntime" "$runtime/licenses/espeak-ng"
stage="$(mktemp -d "$cache/voice.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
fetch() {
  local filename="$1" digest="$2" url="$3"
  if [[ -f "$cache/$filename" ]] && (cd "$cache" && echo "$digest  $filename" | shasum -a 256 -c - >/dev/null); then return; fi
  curl --fail --location --retry 2 --max-time 300 --proto '=https' --proto-redir '=https' "$url" -o "$stage/$filename"
  (cd "$stage" && echo "$digest  $filename" | shasum -a 256 -c -)
  mv "$stage/$filename" "$cache/$filename"
}
ort="onnxruntime-osx-$ort_arch-$version"
fetch "$ort.tgz" "$ort_sha" "https://github.com/microsoft/onnxruntime/releases/download/v$version/$ort.tgz"
fetch "$wheel" "$wheel_sha" "$wheel_url"
rev=4870adfa25b1a32b4361592f1be8a40337c58d6c
fetch "espeak-ng-$rev.tar.gz" cd83f84c4e495f281ac14e919aecf2834306ec1ea1b498de8ef6000f3a0f90de "https://codeload.github.com/espeak-ng/espeak-ng/tar.gz/$rev"
tar -xzf "$cache/$ort.tgz" -C "$stage" "$ort/lib/libonnxruntime.$version.dylib" "$ort/LICENSE" "$ort/ThirdPartyNotices.txt"
install -m 755 "$stage/$ort/lib/libonnxruntime.$version.dylib" "$runtime/lib/libonnxruntime.dylib"
install -m 644 "$stage/$ort/LICENSE" "$stage/$ort/ThirdPartyNotices.txt" "$runtime/licenses/onnxruntime/"
# This upstream archive is only a container for the compiled dylib and dictionaries.
unzip -qq "$cache/$wheel" 'espeakng_loader/libespeak-ng.dylib' 'espeakng_loader/espeak-ng-data/*' -d "$stage"
install -m 755 "$stage/espeakng_loader/libespeak-ng.dylib" "$runtime/lib/"
cp -R "$stage/espeakng_loader/espeak-ng-data" "$runtime/share/"
install -m 644 "$cache/espeak-ng-$rev.tar.gz" "$runtime/licenses/espeak-ng/"
tar -xzOf "$cache/espeak-ng-$rev.tar.gz" "espeak-ng-$rev/COPYING" > "$runtime/licenses/espeak-ng/COPYING"
test -s "$runtime/share/espeak-ng-data/phondata"
for library in "$runtime/lib/"*.dylib; do
  lipo "$library" -verify_arch "$(uname -m)"
  codesign --force --sign - "$library"
done
