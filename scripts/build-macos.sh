#!/bin/bash
# Lycoris ローカル一括ビルド (macOS)
#
# ad-hoc 署名だと TCC がバイナリのハッシュで権限を管理するため、再ビルドのたびに
# マイク / 画面収録の許可が無効になる。このスクリプトはキーチェーンの証書で署名し、
# 権限がビルドをまたいで維持されるようにする。
#
# 使い方:
#   scripts/build-macos.sh [--target aarch64-apple-darwin|x86_64-apple-darwin]
#                          [--install] [--reset-tcc]
#   --install    ビルド後 /Applications/Lycoris.app を置き換える (ダウンロード済みモデルは引き継ぐ)
#   --reset-tcc  マイク / 画面収録の TCC 記録をリセットする (古い許可が残っている時に)
#
# 環境変数:
#   APPLE_SIGNING_IDENTITY  署名に使う証書 (省略時はキーチェーンから自動選択)
#   ALLOW_ADHOC=1           証書がなくても ad-hoc で続行する (権限は再ビルドで消える)
set -euo pipefail

BUNDLE_ID="blog.aota.Lycoris"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ENTITLEMENTS="$ROOT/entitlements.plist"

target=""
install=0
reset_tcc=0
while (($#)); do
    case "$1" in
        --target) target="$2"; shift 2 ;;
        --install) install=1; shift ;;
        --reset-tcc) reset_tcc=1; shift ;;
        -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

if [[ -z "$target" ]]; then
    case "$(uname -m)" in
        arm64) target="aarch64-apple-darwin" ;;
        x86_64) target="x86_64-apple-darwin" ;;
        *) echo "unsupported arch: $(uname -m)" >&2; exit 1 ;;
    esac
fi

log() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

# --- 1. 署名証書を決める ---------------------------------------------------------
identity="${APPLE_SIGNING_IDENTITY:-}"
if [[ -z "$identity" ]]; then
    identities="$(security find-identity -v -p codesigning 2>/dev/null || true)"
    identity="$(grep -o '"Developer ID Application: [^"]*"' <<<"$identities" | head -1 | tr -d '"' || true)"
    [[ -n "$identity" ]] || identity="$(grep -o '"Apple Development: [^"]*"' <<<"$identities" | head -1 | tr -d '"' || true)"
fi
if [[ -z "$identity" ]]; then
    [[ "${ALLOW_ADHOC:-0}" == 1 ]] || die "署名用の証書が見つかりません。APPLE_SIGNING_IDENTITY を指定するか、ALLOW_ADHOC=1 で ad-hoc 署名にしてください (その場合マイク/画面収録の許可は再ビルドごとに消えます)。"
    identity="-"
    log "ad-hoc 署名でビルドします"
else
    log "署名証書: $identity"
fi

# --- 2. entitlements を確認 -----------------------------------------------------
# src-tauri/lib の dylib は他の Team ID で署名済みのため、hardened runtime の
# library validation を無効にしないと起動時に dyld が読み込みを拒否する。
for key in com.apple.security.device.audio-input com.apple.security.cs.disable-library-validation; do
    [[ "$(/usr/libexec/PlistBuddy -c "Print :$key" "$ENTITLEMENTS" 2>/dev/null || true)" == true ]] \
        || die "$ENTITLEMENTS に $key がありません"
done

# --- 3. ビルド ------------------------------------------------------------------
cd "$ROOT"
# yarn が無い環境では npx 経由の yarn 1 を PATH に差し込む (beforeBuildCommand も yarn を呼ぶため)
if ! command -v yarn >/dev/null 2>&1; then
    command -v npx >/dev/null 2>&1 || die "yarn も npx も見つかりません"
    shim_dir="$(mktemp -d)"
    trap 'rm -rf "$shim_dir"' EXIT
    printf '#!/bin/sh\nexec npx --yes yarn@1.22.22 "$@"\n' >"$shim_dir/yarn"
    chmod +x "$shim_dir/yarn"
    export PATH="$shim_dir:$PATH"
    log "yarn が無いため npx yarn@1.22.22 を使用"
fi
node_major="$(node -p 'process.versions.node.split(".")[0]')"
if [[ "$node_major" != 20 ]]; then
    log "警告: package.json は Node 20 指定ですが Node $(node -v) で続行します (engines チェックを無視)"
    export YARN_IGNORE_ENGINES=true
fi
[[ -d node_modules ]] || { log "yarn install"; yarn install --frozen-lockfile; }

# sherpa-rs-sys copies native libraries into <profile>/deps, but recent Cargo
# versions do not necessarily create that directory before its build script runs.
target_dir="${CARGO_TARGET_DIR:-$ROOT/src-tauri/target}"
[[ "$target_dir" = /* ]] || target_dir="$ROOT/$target_dir"
mkdir -p "$target_dir/$target/release/deps" "$target_dir/release/deps"

log "tauri build ($target)"
# CI=true: bundle_dmg.sh に --skip-jenkins を渡し、Finder の AppleScript 操作を省く
#          (非対話環境やオートメーション未許可だと DMG 作成が失敗するため)
# 公証用の変数が残っていると Apple Development 証書で公証を試みて失敗するので外す
env -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID -u APPLE_API_KEY -u APPLE_API_ISSUER \
    -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD \
    APPLE_SIGNING_IDENTITY="$identity" \
    CI=true \
    yarn tauri build --target "$target"

bundle_dir="$target_dir/$target/release/bundle"
app="$bundle_dir/macos/Lycoris.app"
dmg="$(ls -t "$bundle_dir"/dmg/*.dmg 2>/dev/null | head -1 || true)"
[[ -d "$app" ]] || die "$app が見つかりません"

# --- 4. 検証 --------------------------------------------------------------------
log "署名を検証"
codesign --verify --deep --strict "$app"
info="$(codesign -dvv "$app" 2>&1)"
grep -E '^(Identifier|Signature|TeamIdentifier|Authority)=' <<<"$info" | head -4
codesign -d --entitlements - --xml "$app" 2>/dev/null | grep -q disable-library-validation \
    || die "署名に disable-library-validation が含まれていません"
if [[ "$identity" != "-" ]]; then
    grep -q '^Signature=adhoc' <<<"$info" && die "ad-hoc 署名になっています"
    codesign -d -r- "$app" 2>&1 | grep -q 'cdhash' && die "designated requirement が cdhash 依存です"
fi

log "起動テスト (dylib 読み込み確認)"
"$app/Contents/MacOS/Lycoris" >/dev/null 2>&1 &
pid=$!
for _ in 1 2 3 4 5 6; do kill -0 "$pid" 2>/dev/null || break; sleep 1; done
if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
else
    wait "$pid" 2>/dev/null || true
    die "アプリが起動直後に終了しました (~/Library/Logs/DiagnosticReports を確認してください)"
fi

# --- 5. インストール / TCC リセット ---------------------------------------------
if ((install)); then
    log "/Applications/Lycoris.app を置き換え"
    osascript -e "tell application id \"$BUNDLE_ID\" to quit" >/dev/null 2>&1 || true
    pkill -x Lycoris 2>/dev/null || true
    sleep 1
    # ダウンロード済みモデル (vosk / whisper など) はアプリバンドル内に保存されているため、
    # 新しいバンドルに引き継いでから置き換える
    staged="/Applications/.Lycoris.app.new"
    rm -rf "$staged"
    ditto "$app" "$staged"
    old_resources="/Applications/Lycoris.app/Contents/Resources/resources"
    if [[ -d "$old_resources" ]]; then
        log "既存のモデルを引き継ぎ"
        rsync -a --ignore-existing "$old_resources/" "$staged/Contents/Resources/resources/"
    fi
    rm -rf /Applications/Lycoris.app
    mv "$staged" /Applications/Lycoris.app
fi

if ((reset_tcc)); then
    log "TCC をリセット (Microphone / ScreenCapture)"
    tccutil reset Microphone "$BUNDLE_ID" || true
    tccutil reset ScreenCapture "$BUNDLE_ID" || true
fi

log "完了"
echo "  app: $app"
[[ -n "$dmg" ]] && echo "  dmg: $dmg"
if ((reset_tcc)); then
    echo "  起動後にマイクと「画面とシステムオーディオの録音」を許可し、アプリを一度終了して再起動してください。"
fi
