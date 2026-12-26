#!/usr/bin/env bash
# Builds what scripts/ffmpeg-macos.sh links and the bundle step runs, for an
# Intel Mac, from each project's own release.
#
#   scripts/codecs-intel-mac.sh <prefix>
#
# Homebrew stopped making binaries for Intel Macs in September 2026: there
# `brew install svt-av1` builds CMake, and all CMake needs, before the
# library itself, and an hour was not enough. These are four small libraries
# and two tools; CMake and Ninja are on the runner already.
set -euo pipefail

prefix=${1:?a prefix to install into}
work=${CODECS_WORK_DIR:-$(mktemp -d)}
jobs=$(sysctl -n hw.ncpu 2>/dev/null || nproc)
mkdir -p "$prefix/bin" "$prefix/lib" "$work"
export PATH="$prefix/bin:$PATH"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"

# fetch <name> <sha256> <url>: unpacked into $work/<name>.
fetch() {
  local archive=$work/$1.archive
  curl -fsSL --retry 5 --retry-all-errors -o "$archive" "$3"
  echo "$2  $archive" | shasum -a 256 -c - >/dev/null
  mkdir -p "$work/$1"
  tar -xf "$archive" -C "$work/$1" --strip-components 1
  cd "$work/$1"
}

if ! command -v nasm >/dev/null; then
  echo "== nasm"
  fetch nasm 87336eba53b4acfe917424ab5d500d2b0054d9f5148d35c2273ccf2cfb712f0d \
    https://www.nasm.us/pub/nasm/releasebuilds/3.02/nasm-3.02.tar.xz
  ./configure --prefix="$prefix" >/dev/null
  make -j"$jobs" >/dev/null
  cp nasm "$prefix/bin/"
fi

if [ "$(uname)" = Darwin ]; then
  echo "== dylibbundler"
  git clone -q --depth 1 --branch 1.0.5 \
    https://github.com/auriamg/macdylibbundler "$work/dylibbundler"
  make -C "$work/dylibbundler" >/dev/null
  cp "$work/dylibbundler/dylibbundler" "$prefix/bin/"
fi

echo "== Opus"
fetch opus 6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1 \
  https://ftp.osuosl.org/pub/xiph/releases/opus/opus-1.6.1.tar.gz
./configure --prefix="$prefix" --disable-static --disable-doc --disable-extra-programs >/dev/null
make -j"$jobs" install >/dev/null

echo "== libvpx"
fetch libvpx 1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a \
  https://github.com/webmproject/libvpx/archive/refs/tags/v1.17.0.tar.gz
mkdir -p out && cd out
../configure --prefix="$prefix" --enable-shared --disable-static --enable-pic \
  --enable-vp9-highbitdepth --disable-examples --disable-tools --disable-docs \
  --disable-unit-tests --as=nasm >/dev/null
make -j"$jobs" >/dev/null
make install >/dev/null

echo "== dav1d"
fetch dav1d afc5378daba30eafd11d7b4f0ec863270d7b175f38393a2e1e0ff76f3a45c8b9 \
  https://code.videolan.org/videolan/dav1d/-/archive/1.5.5/dav1d-1.5.5.tar.bz2
python3 -m venv "$work/venv"
"$work/venv/bin/pip" -q install meson ninja
export PATH="$work/venv/bin:$PATH"
meson setup out --prefix "$prefix" --libdir lib --buildtype release \
  --default-library shared -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C out install >/dev/null

echo "== SVT-AV1"
fetch svt 9223ce06e6172ad41357ed23b3b00f036e03794b86b0e20ea9ccb3f648b8955d \
  https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v4.3.0/SVT-AV1-v4.3.0.tar.bz2
cmake -S . -B out -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
  -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=ON -DBUILD_APPS=OFF -DBUILD_TESTING=OFF >/dev/null
cmake --build out -j "$jobs" >/dev/null
cmake --install out >/dev/null

# Each library under the full path it is at, so what links it is found by
# dylibbundler without a question.
if [ "$(uname)" = Darwin ]; then
  for lib in "$prefix"/lib/*.dylib; do
    [ -L "$lib" ] && continue
    name=$(basename "$(otool -D "$lib" | tail -1)")
    install_name_tool -id "$prefix/lib/$name" "$lib"
    codesign -f -s - "$lib" 2>/dev/null || true
    otool -D "$lib" | tail -1
    [ -e "$prefix/lib/$name" ]
  done
fi
ls "$prefix/lib"
