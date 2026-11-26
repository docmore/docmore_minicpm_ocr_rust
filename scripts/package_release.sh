#!/usr/bin/env bash
# Build a complete Linux release/deployment package for docmore_minicpm_ocr_rust.
#
# The package contains the release binaries, the PP-DocLayoutV3 ONNX model,
# ONNX Runtime, an installer, a systemd unit and an environment template.
# Run it on Linux, or from Git Bash on Windows (it re-executes itself in WSL).
#
# Usage:
#   scripts/package_release.sh [options]
#
# Options:
#   --version VERSION       Package version (default: Cargo.toml version)
#   --target TARGET         Rust target (default: x86_64-unknown-linux-gnu)
#   --out-dir DIR           Output directory (default: <repo>/dist)
#   --bin-dir DIR           Use prebuilt binaries instead of building
#   --build-dir DIR         Linux-filesystem cargo build directory (WSL/DrvFS)
#   --skip-build            Do not run cargo (requires --bin-dir)
#   --model-dir DIR         PP-DocLayoutV3-onnx directory containing inference.onnx
#   --ort-version VERSION   ONNX Runtime version to bundle (default: 1.32.0)
#   --ort-wheel FILE        Use a Linux onnxruntime wheel instead of downloading
#   --ort-lib FILE          Use an existing libonnxruntime.so*
#   --without-model         Build a slim package without the layout model
#   --without-ort           Build a slim package without ONNX Runtime
#   --no-smoke              Skip the staged-server /health smoke test
#   --no-download           Never download ONNX Runtime; fail if not available
#   --help                  Show this help
#
# Environment:
#   WSL_DISTRO              WSL distro used by the Git Bash wrapper (Ubuntu-24.04)
#   ONNXRUNTIME_PYPI_INDEX  Wheel index used to resolve the ORT download
#                           (default: https://mirrors.aliyun.com/pypi/simple)
#   CARGO                   cargo executable (default: cargo)
#
# Examples:
#   ./scripts/package_release.sh
#   ./scripts/package_release.sh --skip-build --bin-dir /tmp/linux-release
#   ./scripts/package_release.sh --model-dir ../docmore_paddleocr_vl/models/PP-DocLayoutV3-onnx

set -euo pipefail

# ---------------------------------------------------------------------------
# Git Bash / MSYS: re-exec inside WSL so cargo produces an ELF binary.
# ---------------------------------------------------------------------------
case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*)
        WSL_DISTRO="${WSL_DISTRO:-Ubuntu-24.04}"
        if ! command -v wsl.exe >/dev/null 2>&1; then
            echo "error: Git Bash detected but wsl.exe is not available" >&2
            exit 1
        fi
        win_script="$(cygpath -w "$0")"
        wsl_script="$(MSYS_NO_PATHCONV=1 wsl.exe -d "$WSL_DISTRO" -e wslpath -a "$win_script" | tr -d '\r')"
        exec env MSYS_NO_PATHCONV=1 wsl.exe -d "$WSL_DISTRO" -e bash "$wsl_script" "$@"
        ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Non-login shells (including `wsl.exe -e bash script`) may not have rustup's
# PATH entries.
if [[ -f "${CARGO_HOME:-$HOME/.cargo}/env" ]]; then
    # shellcheck disable=SC1090
    . "${CARGO_HOME:-$HOME/.cargo}/env"
fi
TARGET="${TARGET:-x86_64-unknown-linux-gnu}"
OUT_DIR="$ROOT/dist"
VERSION=""
BIN_DIR=""
BUILD_DIR=""
SKIP_BUILD=0
MODEL_DIR=""
ORT_VERSION="${ORT_VERSION:-1.32.0}"
ORT_WHEEL=""
ORT_LIB=""
INCLUDE_MODEL=1
INCLUDE_ORT=1
SMOKE=1
ALLOW_DOWNLOAD=1
PIP_INDEX="${ONNXRUNTIME_PYPI_INDEX:-https://mirrors.aliyun.com/pypi/simple}"
CARGO="${CARGO:-cargo}"
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/docmore-minicpm-ocr"
TMP_DIR=""

usage() {
    sed -n '2,35p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit "${1:-0}"
}

die() {
    echo "error: $*" >&2
    exit 1
}

note() {
    printf '==> %s\n' "$*"
}

cleanup() {
    if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
        rm -rf "$TMP_DIR"
    fi
}
trap cleanup EXIT

need_value() {
    [[ $# -ge 2 && -n "$2" ]] || die "$1 needs a value"
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version) need_value "$1" "${2:-}"; VERSION="$2"; shift 2 ;;
        --version=*) VERSION="${1#*=}"; shift ;;
        --target) need_value "$1" "${2:-}"; TARGET="$2"; shift 2 ;;
        --target=*) TARGET="${1#*=}"; shift ;;
        --out-dir) need_value "$1" "${2:-}"; OUT_DIR="$2"; shift 2 ;;
        --out-dir=*) OUT_DIR="${1#*=}"; shift ;;
        --bin-dir) need_value "$1" "${2:-}"; BIN_DIR="$2"; shift 2 ;;
        --bin-dir=*) BIN_DIR="${1#*=}"; shift ;;
        --build-dir) need_value "$1" "${2:-}"; BUILD_DIR="$2"; shift 2 ;;
        --build-dir=*) BUILD_DIR="${1#*=}"; shift ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        --model-dir) need_value "$1" "${2:-}"; MODEL_DIR="$2"; shift 2 ;;
        --model-dir=*) MODEL_DIR="${1#*=}"; shift ;;
        --ort-version) need_value "$1" "${2:-}"; ORT_VERSION="$2"; shift 2 ;;
        --ort-version=*) ORT_VERSION="${1#*=}"; shift ;;
        --ort-wheel) need_value "$1" "${2:-}"; ORT_WHEEL="$2"; shift 2 ;;
        --ort-wheel=*) ORT_WHEEL="${1#*=}"; shift ;;
        --ort-lib) need_value "$1" "${2:-}"; ORT_LIB="$2"; shift 2 ;;
        --ort-lib=*) ORT_LIB="${1#*=}"; shift ;;
        --without-model) INCLUDE_MODEL=0; shift ;;
        --without-ort) INCLUDE_ORT=0; shift ;;
        --no-smoke) SMOKE=0; shift ;;
        --no-download) ALLOW_DOWNLOAD=0; shift ;;
        --help | -h) usage 0 ;;
        *) die "unknown option: $1 (try --help)" ;;
    esac
done

if [[ -z "$VERSION" ]]; then
    VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
fi
[[ -n "$VERSION" ]] || die "cannot determine version from Cargo.toml"

case "$TARGET" in
    x86_64-unknown-linux-gnu) ARCH=x86_64; PLATFORM=linux-x86_64 ;;
    aarch64-unknown-linux-gnu) ARCH=aarch64; PLATFORM=linux-aarch64 ;;
    *) die "unsupported target: $TARGET (supported: x86_64/aarch64-unknown-linux-gnu)" ;;
esac

PKG_NAME="docmore_minicpm_ocr_rust-${VERSION}-${PLATFORM}"
STAGE="$OUT_DIR/$PKG_NAME"
ARCHIVE="$OUT_DIR/$PKG_NAME.tar.gz"

[[ -d "$ROOT/src" ]] || die "not a source checkout: $ROOT"
mkdir -p "$OUT_DIR" "$CACHE_DIR"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/docmore-minicpm-pkg.XXXXXX")"

# ---------------------------------------------------------------------------
# Build
# ---------------------------------------------------------------------------
if [[ "$SKIP_BUILD" -eq 0 ]]; then
    command -v "$CARGO" >/dev/null 2>&1 || die "cargo not found; install Rust or pass --skip-build --bin-dir"
    # A cargo target directory on /mnt/* (WSL DrvFS) is extremely slow. Build
    # from a copy on the Linux filesystem, keeping a reusable target cache.
    if [[ -z "$BUILD_DIR" && "$ROOT" == /mnt/* ]]; then
        BUILD_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/docmore-minicpm-ocr/build"
    fi
    if [[ -n "$BUILD_DIR" ]]; then
        mkdir -p "$BUILD_DIR"
        note "syncing sources to $BUILD_DIR"
        tar -C "$ROOT" --exclude=./target --exclude=./.git --exclude=./dist -cf - . \
            | tar -C "$BUILD_DIR" -xf -
        note "building $TARGET release (locked) in $BUILD_DIR"
        (cd "$BUILD_DIR" && "$CARGO" build --release --locked --target "$TARGET")
        BIN_DIR="$BUILD_DIR/target/$TARGET/release"
    else
        note "building $TARGET release (locked)"
        (cd "$ROOT" && "$CARGO" build --release --locked --target "$TARGET")
        BIN_DIR="$ROOT/target/$TARGET/release"
    fi
fi
[[ -n "$BIN_DIR" && -d "$BIN_DIR" ]] || die "binary directory not found: ${BIN_DIR:-<empty>}"

for binary in docmore-minicpm-ocr minicpm-ocr docmore-minicpm-ocr-serve; do
    [[ -f "$BIN_DIR/$binary" ]] || die "missing binary: $BIN_DIR/$binary"
done

# ---------------------------------------------------------------------------
# Stage binaries and metadata
# ---------------------------------------------------------------------------
note "staging $PKG_NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/bin" "$STAGE/lib" "$STAGE/models/PP-DocLayoutV3-onnx"

for binary in docmore-minicpm-ocr minicpm-ocr docmore-minicpm-ocr-serve; do
    install -m 0755 "$BIN_DIR/$binary" "$STAGE/bin/$binary"
done

if command -v file >/dev/null 2>&1; then
    file "$STAGE/bin/docmore-minicpm-ocr-serve" | grep -q 'ELF 64-bit' \
        || die "staged server is not a 64-bit ELF binary"
fi

HOST_ARCH="$(uname -m)"
if [[ "$HOST_ARCH" == "$ARCH" ]]; then
    SERVER_VERSION="$("$STAGE/bin/docmore-minicpm-ocr-serve" --version)"
    [[ "$SERVER_VERSION" == *"$VERSION"* ]] \
        || die "version mismatch: binary reports '$SERVER_VERSION', expected $VERSION"
    note "verified staged binary: $SERVER_VERSION"
else
    note "warning: cannot execute $ARCH binary on $HOST_ARCH; skipped --version check"
fi

# ---------------------------------------------------------------------------
# ONNX Runtime
# ---------------------------------------------------------------------------
ORT_LIB_NAME=""
MODEL_SHA=""
ORT_SHA=""

if [[ "$INCLUDE_ORT" -eq 1 ]]; then
    if [[ -z "$ORT_LIB" ]]; then
        if [[ -z "$ORT_WHEEL" ]]; then
            wheel_name="onnxruntime-${ORT_VERSION}-cp312-cp312-manylinux_2_28_${ARCH}.whl"
            ORT_WHEEL="$CACHE_DIR/$wheel_name"
            if [[ ! -f "$ORT_WHEEL" ]]; then
                [[ "$ALLOW_DOWNLOAD" -eq 1 ]] || die "ONNX Runtime wheel not cached: $ORT_WHEEL"
                command -v python3 >/dev/null 2>&1 || die "python3 is required to download/extract the ONNX Runtime wheel"
                note "downloading $wheel_name"
                wheel_url="$(python3 - "$ORT_VERSION" "$ARCH" "$wheel_name" "$PIP_INDEX" <<'PY'
import re
import sys
import urllib.parse
import urllib.request

version, arch, wheel_name, index = sys.argv[1:]
base = index.rstrip("/") + "/onnxruntime/"
html = urllib.request.urlopen(base, timeout=90).read().decode("utf-8", "replace")
match = re.search(r'href="([^"]*' + re.escape(wheel_name) + r'[^"]*)"', html)
if not match:
    raise SystemExit("wheel not found on index: " + wheel_name)
print(urllib.parse.urljoin(base, match.group(1).split("#", 1)[0]))
PY
)"
                curl -fL --retry 3 --retry-delay 2 -o "$ORT_WHEEL.part" "$wheel_url"
                mv "$ORT_WHEEL.part" "$ORT_WHEEL"
            fi
        else
            [[ -f "$ORT_WHEEL" ]] || die "ORT wheel not found: $ORT_WHEEL"
        fi
        command -v python3 >/dev/null 2>&1 || die "python3 is required to extract the ONNX Runtime wheel"
        python3 - "$ORT_WHEEL" "$STAGE/lib" "$ORT_VERSION" <<'PY'
import os
import shutil
import sys
import zipfile

wheel, out_dir, version = sys.argv[1:]
wanted = {
    f"onnxruntime/capi/libonnxruntime.so.{version}": f"libonnxruntime.so.{version}",
    "onnxruntime/capi/libonnxruntime_providers_shared.so": "libonnxruntime_providers_shared.so",
    "onnxruntime/LICENSE": "LICENSE.onnxruntime",
}
found = set()
with zipfile.ZipFile(wheel) as archive:
    for member in archive.infolist():
        target = wanted.get(member.filename)
        if not target:
            continue
        path = os.path.join(out_dir, target)
        with archive.open(member) as source, open(path, "wb") as destination:
            shutil.copyfileobj(source, destination)
        os.chmod(path, 0o755 if target.endswith(".so") or ".so." in target else 0o644)
        found.add(target)
missing = set(wanted.values()) - found
if f"libonnxruntime.so.{version}" not in found:
    raise SystemExit("wheel has no libonnxruntime.so." + version + "; found: " + repr(sorted(found)))
print("extracted: " + ", ".join(sorted(found)))
PY
        ORT_LIB_NAME="libonnxruntime.so.${ORT_VERSION}"
    else
        [[ -f "$ORT_LIB" ]] || die "ORT library not found: $ORT_LIB"
        ORT_LIB_NAME="$(basename "$ORT_LIB")"
        install -m 0755 "$ORT_LIB" "$STAGE/lib/$ORT_LIB_NAME"
        providers="$(dirname "$ORT_LIB")/libonnxruntime_providers_shared.so"
        if [[ -f "$providers" ]]; then
            install -m 0755 "$providers" "$STAGE/lib/libonnxruntime_providers_shared.so"
        fi
    fi
    [[ -f "$STAGE/lib/$ORT_LIB_NAME" ]] || die "ORT library was not staged"
    ORT_SHA="$(sha256sum "$STAGE/lib/$ORT_LIB_NAME" | awk '{print $1}')"
    note "bundled ONNX Runtime: $ORT_LIB_NAME ($ORT_SHA)"
else
    note "warning: building without ONNX Runtime (--without-ort); layout will be unavailable"
fi

# ---------------------------------------------------------------------------
# Layout model
# ---------------------------------------------------------------------------
if [[ "$INCLUDE_MODEL" -eq 1 ]]; then
    if [[ -z "$MODEL_DIR" ]]; then
        for candidate in \
            "$ROOT/models/PP-DocLayoutV3-onnx" \
            "$ROOT/../docmore_paddleocr_vl/models/PP-DocLayoutV3-onnx" \
            "$ROOT/../docmore_glmocr/models/PP-DocLayoutV3-onnx"; do
            if [[ -f "$candidate/inference.onnx" ]]; then
                MODEL_DIR="$candidate"
                break
            fi
        done
    fi
    [[ -n "$MODEL_DIR" && -f "$MODEL_DIR/inference.onnx" ]] \
        || die "PP-DocLayoutV3 inference.onnx not found; pass --model-dir or --without-model"
    note "bundling layout model: $MODEL_DIR/inference.onnx"
    install -m 0644 "$MODEL_DIR/inference.onnx" "$STAGE/models/PP-DocLayoutV3-onnx/inference.onnx"
    MODEL_SHA="$(sha256sum "$STAGE/models/PP-DocLayoutV3-onnx/inference.onnx" | awk '{print $1}')"
else
    rmdir "$STAGE/models/PP-DocLayoutV3-onnx" "$STAGE/models"
    note "warning: building without the layout model (--without-model)"
fi

# ---------------------------------------------------------------------------
# Deployment files
# ---------------------------------------------------------------------------
cat >"$STAGE/.env.example" <<EOF
# MiniCPM-OCR upstream (OpenAI-compatible). Edit this before starting.
OPENAI_API_BASE=http://127.0.0.1:18016/v1
OPENAI_MODEL_NAME=minicpm-ocr-doc
OPENAI_API_KEY=
MAX_WORKERS=2

# Layout stage (bundled when the package was built complete).
USE_LAYOUT_DETECTION=$([[ "$INCLUDE_MODEL" -eq 1 && "$INCLUDE_ORT" -eq 1 ]] && echo true || echo false)
LAYOUT_MODEL_DIR=./models/PP-DocLayoutV3-onnx
ORT_DYLIB_PATH=./lib/${ORT_LIB_NAME:-libonnxruntime.so.${ORT_VERSION}}
LAYOUT_TARGET_SIZE=800
LAYOUT_THRESHOLD=0.3

# HTTP server.
MINICPM_OCR_SERVER_HOST=0.0.0.0
MINICPM_OCR_SERVER_PORT=18900
MINICPM_OCR_SERVER_MAX_CONCURRENT=2
MINICPM_OCR_SERVER_MAX_PAGES=20
EOF

cat >"$STAGE/run-server.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
BASE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$BASE"
exec "$BASE/bin/docmore-minicpm-ocr-serve" "$@"
EOF
chmod 0755 "$STAGE/run-server.sh"

cat >"$STAGE/docmore-minicpm-ocr.service" <<'EOF'
[Unit]
Description=docmore MiniCPM-OCR OpenAI-compatible API
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=@PREFIX@
EnvironmentFile=-@PREFIX@/.env
ExecStart=@PREFIX@/run-server.sh
Restart=on-failure
RestartSec=3
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF

cat >"$STAGE/install.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

PREFIX=/opt/docmore-minicpm-ocr
START=0
NO_SYSTEMD=0
usage() {
    cat <<'USAGE'
Usage: sudo ./install.sh [--prefix DIR] [--start] [--no-systemd]

Copies this package to PREFIX (default /opt/docmore-minicpm-ocr), creates
/usr/local/bin links and installs a systemd unit. --start enables and starts
the service immediately. The unit is enabled but left stopped by default.
USAGE
}
while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; shift ;;
        --start) START=1; shift ;;
        --no-systemd) NO_SYSTEMD=1; shift ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
[[ "$(id -u)" -eq 0 ]] || { echo "run as root (sudo ./install.sh)" >&2; exit 1; }
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$PREFIX"
if [[ "$SRC" != "$PREFIX" ]]; then
    cp -a "$SRC"/. "$PREFIX"/
fi
if [[ ! -f "$PREFIX/.env" ]]; then
    cp "$PREFIX/.env.example" "$PREFIX/.env"
    echo "created $PREFIX/.env (edit OPENAI_API_BASE before starting)"
fi
chmod 0755 "$PREFIX/run-server.sh" "$PREFIX/bin/"*
for binary in docmore-minicpm-ocr minicpm-ocr docmore-minicpm-ocr-serve; do
    ln -sfn "$PREFIX/bin/$binary" "/usr/local/bin/$binary"
done
if [[ "$NO_SYSTEMD" -eq 0 ]]; then
    sed "s|@PREFIX@|$PREFIX|g" "$PREFIX/docmore-minicpm-ocr.service" \
        >/etc/systemd/system/docmore-minicpm-ocr.service
    systemctl daemon-reload
    systemctl enable docmore-minicpm-ocr.service
    if [[ "$START" -eq 1 ]]; then
        systemctl restart docmore-minicpm-ocr.service
        systemctl --no-pager --lines=5 status docmore-minicpm-ocr.service || true
    else
        echo "installed and enabled; start with: systemctl start docmore-minicpm-ocr"
    fi
fi
echo "installed to $PREFIX"
EOF
chmod 0755 "$STAGE/install.sh"

cp "$ROOT/README.md" "$STAGE/README.md"

cat >"$STAGE/DEPLOY.md" <<EOF
# Deployment package

This is the complete runtime package for \`docmore_minicpm_ocr_rust\`
v$VERSION ($TARGET). It contains:

- \`bin/\` — the CLI, alias CLI and HTTP server
- \`models/PP-DocLayoutV3-onnx/inference.onnx\` — layout stage model
  $( [[ "$INCLUDE_MODEL" -eq 1 ]] && echo "" || echo "(NOT included in this slim build)" )
- \`lib/libonnxruntime.so.${ORT_VERSION}\` — ONNX Runtime
  $( [[ "$INCLUDE_ORT" -eq 1 ]] && echo "" || echo "(NOT included in this slim build)" )
- \`install.sh\`, \`run-server.sh\`, systemd unit and \`.env.example\`

The MiniCPM-OCR **recognition** model is not bundled: the server calls an
OpenAI-compatible endpoint configured by \`OPENAI_API_BASE\`.

## Quick start

\`\`\`sh
tar xzf ${PKG_NAME}.tar.gz
cd ${PKG_NAME}
cp .env.example .env        # set OPENAI_API_BASE
./run-server.sh --host 0.0.0.0 --port 18900
curl -s http://127.0.0.1:18900/health
\`\`\`

Expected health when the bundled layout assets load:

\`\`\`json
{"status":"ok","backend":"minicpm-ocr-doc","layout_available":true,...}
\`\`\`

## systemd

\`\`\`sh
sudo ./install.sh --prefix /opt/docmore-minicpm-ocr
sudoedit /opt/docmore-minicpm-ocr/.env
sudo systemctl start docmore-minicpm-ocr
sudo systemctl status docmore-minicpm-ocr
\`\`\`

\`install.sh\` copies the package, links the binaries in \`/usr/local/bin\`,
creates \`.env\` from the template and installs/enables the unit. The service is
not started unless \`--start\` is passed.

## Requirements

- x86_64 Linux, glibc 2.28+ (built on Ubuntu 24.04 / glibc 2.39)
- \`libstdc++6\` (usually present on Ubuntu/Debian)
- ~2 GB RAM recommended with the layout model
- A reachable MiniCPM-OCR upstream; layout also needs no GPU (CPU ORT)

## Notes

- \`layout_available:false\` means either the ONNX Runtime library, the model
  or the ONNX session could not be loaded; check \`/health\` and the service log.
- Without the layout model the \`minicpm-ocr-doc\` alias falls back to
  whole-page OCR, matching the Python implementation.
EOF

cat >"$STAGE/BUILD_INFO.txt" <<EOF
package:        $PKG_NAME
source:         docmore_minicpm_ocr_rust v$VERSION
target:         $TARGET
built_at_utc:   $(date -u +%Y-%m-%dT%H:%M:%SZ)
build_host:     $(uname -srm)
rustc:          $(rustc -V 2>/dev/null || echo unknown)
cargo:          $("$CARGO" -V 2>/dev/null || echo unknown)
onnxruntime:    $([[ "$INCLUDE_ORT" -eq 1 ]] && echo "$ORT_VERSION ($ORT_SHA)" || echo not bundled)
layout_model:   $([[ "$INCLUDE_MODEL" -eq 1 ]] && echo "PP-DocLayoutV3 ($MODEL_SHA)" || echo not bundled)
EOF

# Checksums of everything in the package (before adding the checksum file).
(
    cd "$STAGE"
    find . -type f ! -name SHA256SUMS -print0 \
        | sort -z \
        | xargs -0 sha256sum
) >"$STAGE/SHA256SUMS"

# ---------------------------------------------------------------------------
# Smoke test: start the staged server and require layout_available=true.
# ---------------------------------------------------------------------------
if [[ "$SMOKE" -eq 1 && "$INCLUDE_MODEL" -eq 1 && "$INCLUDE_ORT" -eq 1 && "$HOST_ARCH" == "$ARCH" ]]; then
    command -v curl >/dev/null 2>&1 || die "curl is required for the smoke test; use --no-smoke"
    SMOKE_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
    SMOKE_LOG="$TMP_DIR/smoke.log"
    note "smoke-testing staged server on 127.0.0.1:$SMOKE_PORT"
    (
        cd "$STAGE"
        OPENAI_API_BASE="http://127.0.0.1:9/v1" \
        OPENAI_MODEL_NAME=minicpm-ocr-doc \
        USE_LAYOUT_DETECTION=true \
        LAYOUT_MODEL_DIR="$STAGE/models/PP-DocLayoutV3-onnx" \
        ORT_DYLIB_PATH="$STAGE/lib/$ORT_LIB_NAME" \
        MINICPM_OCR_SERVER_HOST=127.0.0.1 \
        MINICPM_OCR_SERVER_PORT="$SMOKE_PORT" \
        MINICPM_OCR_SERVER_MAX_CONCURRENT=1 \
        "$STAGE/bin/docmore-minicpm-ocr-serve" >"$SMOKE_LOG" 2>&1 &
        echo $! >"$TMP_DIR/smoke.pid"
    )
    SMOKE_PID="$(cat "$TMP_DIR/smoke.pid")"
    trap 'kill "$SMOKE_PID" 2>/dev/null || true; cleanup' EXIT
    health=""
    for _ in $(seq 1 60); do
        if health="$(curl -fsS --max-time 2 "http://127.0.0.1:$SMOKE_PORT/health" 2>/dev/null)"; then
            break
        fi
        sleep 0.5
    done
    kill "$SMOKE_PID" 2>/dev/null || true
    wait "$SMOKE_PID" 2>/dev/null || true
    trap cleanup EXIT
    if [[ -z "$health" ]]; then
        cat "$SMOKE_LOG" >&2 || true
        die "smoke test failed: server did not answer /health"
    fi
    if [[ "$health" != *'"layout_available":true'* ]]; then
        echo "$health" >&2
        cat "$SMOKE_LOG" >&2 || true
        die "smoke test failed: layout_available is not true (ONNX Runtime/model load failed)"
    fi
    note "smoke test passed: $health"
elif [[ "$SMOKE" -eq 1 ]]; then
    note "warning: smoke test skipped (slim package or non-native binary)"
fi

# ---------------------------------------------------------------------------
# Archive
# ---------------------------------------------------------------------------
note "creating $ARCHIVE"
rm -f "$ARCHIVE" "$ARCHIVE.sha256"
# Archive from a Linux-filesystem copy with explicit modes/ownership. A Windows
# drive mounted under WSL reports every file as 0777 and would make the
# extracted package non-deterministic.
TAR_ROOT="$TMP_DIR/tar"
mkdir -p "$TAR_ROOT"
cp -a "$STAGE" "$TAR_ROOT/$PKG_NAME"
find "$TAR_ROOT/$PKG_NAME" -type d -exec chmod 0755 {} +
find "$TAR_ROOT/$PKG_NAME" -type f -exec chmod 0644 {} +
chmod 0755 "$TAR_ROOT/$PKG_NAME/bin/"* "$TAR_ROOT/$PKG_NAME/run-server.sh" "$TAR_ROOT/$PKG_NAME/install.sh"
tar --owner=0 --group=0 -C "$TAR_ROOT" -czf "$ARCHIVE" "$PKG_NAME"
(
    cd "$OUT_DIR"
    sha256sum "$(basename "$ARCHIVE")" >"$(basename "$ARCHIVE").sha256"
)

SIZE="$(du -h "$ARCHIVE" | awk '{print $1}')"
cat <<EOF

Package:   $ARCHIVE
Size:      $SIZE
SHA256:    $(awk '{print $1}' "$ARCHIVE.sha256")
Staged:    $STAGE
Checksums: $STAGE/SHA256SUMS

Deploy with:
  workbench upload "$ARCHIVE" /root/ --instance-id <id> --region <region>
  workbench exec --instance-id <id> --region <region> --command \\
    "cd /root && tar xzf $(basename "$ARCHIVE") && cd $PKG_NAME && cp .env.example .env"
EOF