#!/usr/bin/env bash
# Build and package the Apple Silicon macOS app bundle.
set -euo pipefail

fail() {
    echo "error: $*" >&2
    exit 1
}

skip_build=0
for argument in "$@"; do
    case "$argument" in
        --skip-build)
            skip_build=1
            ;;
        *)
            fail "Unknown argument: $argument (supported: --skip-build)"
            ;;
    esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
    fail "This packaging script must run on macOS."
fi
if [[ "$(uname -m)" != "arm64" ]]; then
    fail "This packaging script requires an Apple Silicon (arm64) host."
fi

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
cargo_toml="$repo_root/Cargo.toml"

# Read the package version from the workspace package table, not from dependency entries.
version=""
in_package=0
while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%$'\r'}"
    if [[ "$line" =~ ^[[:space:]]*\[([^]]+)\][[:space:]]*$ ]]; then
        if [[ "${BASH_REMATCH[1]}" == "package" || "${BASH_REMATCH[1]}" == "workspace.package" ]]; then
            in_package=1
        else
            in_package=0
        fi
        continue
    fi
    if [[ $in_package -eq 1 && "$line" =~ ^[[:space:]]*version[[:space:]]*=[[:space:]]*\"([^\"]+)\"[[:space:]]*$ ]]; then
        version="${BASH_REMATCH[1]}"
        break
    fi
done < "$cargo_toml"
[[ -n "$version" ]] || fail "Could not read the package version from $cargo_toml"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"
package_name="SLKTR-${version}-macos-arm64"
zip_name="SLKTR-${version}-macos-arm64.zip"
sums_name="SHA256SUMS-macos-arm64.txt"
dist_dir="$repo_root/dist"
exe_path="$repo_root/target/release/slktr"
tool_names=(slktr-cli slktr-mcp)

if [[ $skip_build -eq 0 ]]; then
    (cd "$repo_root" && cargo build --release --locked --workspace)
else
    echo "Skipping build (--skip-build)"
fi
[[ -x "$exe_path" ]] || fail "Release executable not found or not executable: $exe_path"
lipo -archs "$exe_path" | grep -qw arm64 || fail "Release executable is not an arm64 Mach-O binary."
for tool in "${tool_names[@]}"; do
    tool_path="$repo_root/target/release/$tool"
    [[ -x "$tool_path" ]] || fail "Release executable not found or not executable: $tool_path"
    lipo -archs "$tool_path" | grep -qw arm64 || fail "$tool is not an arm64 Mach-O binary."
done

temp_root="$(mktemp -d "${TMPDIR:-/tmp}/slktr-macos.XXXXXX")"
cleanup() {
    rm -rf "$temp_root"
}
trap cleanup EXIT

stage_dir="$temp_root/$package_name"
app_dir="$stage_dir/SLKTR.app"
contents_dir="$app_dir/Contents"
macos_dir="$contents_dir/MacOS"
resources_dir="$contents_dir/Resources"
library_dir="$resources_dir/Library"
presets_dir="$library_dir/Presets"
mkdir -p "$macos_dir" "$presets_dir" "$dist_dir"

echo "Packaging SLKTR $version for macOS arm64"

install -m 755 "$exe_path" "$macos_dir/slktr"
# The command line programs sit next to the app, not inside it.
for tool in "${tool_names[@]}"; do
    install -m 755 "$repo_root/target/release/$tool" "$stage_dir/$tool"
done

# Build SLKTR.icns from the checked-in application icon using macOS built-ins.
icon_source="$repo_root/assets/slktr-icon.png"
[[ -f "$icon_source" ]] || fail "Missing app icon: $icon_source"
iconset_dir="$temp_root/SLKTR.iconset"
mkdir -p "$iconset_dir"
make_icon() {
    local name="$1"
    local size="$2"
    sips -z "$size" "$size" "$icon_source" --out "$iconset_dir/$name" >/dev/null
}
make_icon "icon_16x16.png" 16
make_icon "icon_16x16@2x.png" 32
make_icon "icon_32x32.png" 32
make_icon "icon_32x32@2x.png" 64
make_icon "icon_128x128.png" 128
make_icon "icon_128x128@2x.png" 256
make_icon "icon_256x256.png" 256
make_icon "icon_256x256@2x.png" 512
make_icon "icon_512x512.png" 512
make_icon "icon_512x512@2x.png" 1024
iconutil -c icns "$iconset_dir" -o "$resources_dir/SLKTR.icns"
[[ -s "$resources_dir/SLKTR.icns" ]] || fail "iconutil did not create SLKTR.icns"

cat > "$contents_dir/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>SLKTR</string>
    <key>CFBundleExecutable</key>
    <string>slktr</string>
    <key>CFBundleIconFile</key>
    <string>SLKTR.icns</string>
    <key>CFBundleIdentifier</key>
    <string>app.slktr.slktr</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>SLKTR</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>MacOSX</string>
    </array>
    <key>CFBundleVersion</key>
    <string>${version}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.music</string>
    <key>LSMinimumSystemVersion</key>
    <string>${MACOSX_DEPLOYMENT_TARGET}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>SLKTR uses audio input devices for its Live Input decks.</string>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
</dict>
</plist>
EOF
plutil -lint "$contents_dir/Info.plist" >/dev/null
plist_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$contents_dir/Info.plist")"
[[ "$plist_version" == "$version" ]] \
    || fail "Info.plist version does not match Cargo.toml ($version)."

# Copy verified preset audio from the checked-in manifests into Resources/Library.
preset_ids=(reggae roots steppers grime uk-garage wheels-fx)
preset_names=(Reggae Roots Steppers Grime "UK Garage" "Wheels + FX")
hashes_file="$temp_root/preset-hashes.txt"
: > "$hashes_file"
hashes_count=0
for index in "${!preset_ids[@]}"; do
    id="${preset_ids[$index]}"
    name="${preset_names[$index]}"
    manifest="$repo_root/assets/sample-kits/manifests/$id.json"
    [[ -f "$manifest" ]] || fail "Missing preset manifest: $manifest"
    parsed_pads="$temp_root/$id-pads.tsv"
    python3 - "$manifest" "$id" "$name" "$parsed_pads" <<'PY' || fail "Invalid preset manifest: $manifest"
import json, pathlib, sys

manifest_path, expected_id, expected_name, out_path = sys.argv[1:5]
data = json.loads(pathlib.Path(manifest_path).read_text(encoding="utf-8"))
if data.get("id") != expected_id or data.get("name") != expected_name:
    sys.exit(f"Invalid preset manifest identity: {expected_id}")
pads = data.get("pads")
if not isinstance(pads, list) or len(pads) != 16:
    sys.exit(f"Expected 16 pads in {manifest_path}")
lines = []
for idx, pad in enumerate(pads):
    slot = pad.get("slot")
    file_name = pad.get("file", "")
    sha = str(pad.get("sha256", "")).lower()
    if slot != idx or not isinstance(file_name, str) or "\t" in file_name or "\n" in file_name:
        sys.exit(f"Invalid pad entry at index {idx} in {manifest_path}")
    lines.append(f"{slot}\t{file_name}\t{sha}")
pathlib.Path(out_path).write_text("\n".join(lines) + "\n", encoding="utf-8")
PY
    mkdir -p "$presets_dir/$name"
    slot=0
    while IFS=$'\t' read -r manifest_slot file_name expected_sha; do
        prefix="$(printf '%02d - ' $((slot + 1)))"
        [[ "$manifest_slot" == "$slot" ]] || fail "Invalid slot in $manifest at index $slot"
        case "$file_name" in
            */*|*\\*)
                fail "Invalid preset path in $manifest: $file_name"
                ;;
        esac
        [[ "$file_name" == "$prefix"*.flac ]] \
            || fail "Invalid preset filename in $manifest: $file_name"
        source="$repo_root/assets/presets/$name/$file_name"
        [[ -f "$source" ]] || fail "Missing preset audio: $source"
        destination="$presets_dir/$name/$file_name"
        cp "$source" "$destination"
        actual_sha="$(shasum -a 256 "$destination" | awk '{print $1}')"
        [[ "$actual_sha" == "$expected_sha" ]] \
            || fail "Preset SHA-256 mismatch: $name/$file_name"
        if grep -Fxq "$actual_sha" "$hashes_file"; then
            fail "Duplicate preset audio: $name/$file_name"
        fi
        printf '%s\n' "$actual_sha" >> "$hashes_file"
        hashes_count=$((hashes_count + 1))
        slot=$((slot + 1))
    done < "$parsed_pads"
    [[ "$slot" -eq 16 ]] || fail "Expected 16 pads in $manifest, read $slot"
done
[[ "$hashes_count" -eq 96 ]] || fail "Expected 96 verified preset FLACs, found $hashes_count"

for doc in CREDITS.txt PADS.md PRESETS.md; do
    source="$repo_root/assets/presets/$doc"
    [[ -f "$source" ]] || fail "Missing preset guide: $source"
    cp "$source" "$library_dir/$doc"
done

for doc in README.md CHANGELOG.md; do
    source="$repo_root/$doc"
    [[ -f "$source" ]] || fail "Required release file missing: $source"
    cp "$source" "$stage_dir/$doc"
done

python3 "$repo_root/scripts/build_manual.py" "$stage_dir/Manual.html" || fail "Could not build Manual.html."
# Keep a copy inside the app bundle so the in-app Help / Manual entry finds it on macOS.
cp "$stage_dir/Manual.html" "$resources_dir/Manual.html"
[[ -s "$resources_dir/Manual.html" ]] || fail "Missing bundled manual: $resources_dir/Manual.html"

license_sources=(
    "SLKTR - MIT|LICENSE"
    "OpenMono font - SIL Open Font License 1.1|assets/fonts/OpenMono-OFL.txt"
    "OpenMono Nerd icon glyphs - Apache License 2.0|assets/icons/OpenMono-Nerd-Icons-LICENSE.txt"
)
{
    first=1
    for entry in "${license_sources[@]}"; do
        title="${entry%%|*}"
        relative="${entry#*|}"
        source="$repo_root/$relative"
        [[ -f "$source" ]] || fail "Missing license file: $source"
        [[ -s "$source" ]] || fail "Empty license: $title"
        if [[ $first -eq 0 ]]; then
            printf '\n\n'
        fi
        printf '=== %s ===\n\n' "$title"
        cat "$source"
        first=0
    done
    printf '\n'
} > "$stage_dir/LICENSE"
[[ -s "$stage_dir/LICENSE" ]] || fail "Combined LICENSE is empty."

# Ad-hoc sign the complete bundle so Apple Silicon does not immediately SIGKILL it.
codesign --force --deep --sign - "$app_dir"
codesign --verify --deep --strict --verbose=2 "$app_dir"
for tool in "${tool_names[@]}"; do
    codesign --force --sign - "$stage_dir/$tool"
    codesign --verify --strict --verbose=2 "$stage_dir/$tool"
    # slktr-mcp prints its version to stderr: stdout is reserved for its protocol.
    tool_version="$("$stage_dir/$tool" --version 2>&1)" || fail "$tool --version failed: $tool_version"
    [[ "$tool_version" == "$tool $version" ]] \
        || fail "Expected '$tool $version' from --version, got '$tool_version'"
done

staged_files_before="$temp_root/staged-before-smoke.txt"
find "$stage_dir" -type f -print | sed "s|^$stage_dir/||" | LC_ALL=C sort > "$staged_files_before"

# Isolation smoke test: Finder-style launch from /tmp with clean HOME/XDG_CONFIG_HOME.
smoke_root="$temp_root/smoke"
smoke_home="$smoke_root/home"
smoke_config="$smoke_root/config"
smoke_png="$smoke_root/smoke.png"
mkdir -p "$smoke_home" "$smoke_config" "$smoke_root/tmp"
app_exe="$macos_dir/slktr"
(
    cd /tmp
    unset APPDATA
    HOME="$smoke_home" \
    XDG_CONFIG_HOME="$smoke_config" \
    SLKTR_SAMPLE_KIT=1 \
    "$app_exe" --snap "$smoke_png" --size 1600x960 --scale 1
) &
smoke_pid=$!
smoke_elapsed=0
while kill -0 "$smoke_pid" 2>/dev/null; do
    if [[ $smoke_elapsed -ge 120 ]]; then
        kill -TERM "$smoke_pid" 2>/dev/null || true
        sleep 1
        kill -KILL "$smoke_pid" 2>/dev/null || true
        wait "$smoke_pid" 2>/dev/null || true
        fail "Isolation smoke test timed out after 120 seconds"
    fi
    sleep 1
    smoke_elapsed=$((smoke_elapsed + 1))
done
smoke_status=0
wait "$smoke_pid" || smoke_status=$?
if [[ $smoke_status -ne 0 ]]; then
    fail "Isolation smoke test exited with code $smoke_status"
fi
[[ -s "$smoke_png" ]] || fail "Isolation smoke test did not write a non-empty snapshot: $smoke_png"

staged_files_after="$temp_root/staged-after-smoke.txt"
find "$stage_dir" -type f -print | sed "s|^$stage_dir/||" | LC_ALL=C sort > "$staged_files_after"
if ! diff -u "$staged_files_before" "$staged_files_after"; then
    fail "Isolation smoke test changed files in the staged bundle."
fi
echo "Isolation smoke test passed (clean HOME/XDG_CONFIG_HOME, CWD /tmp)"

temp_zip="$temp_root/$zip_name"
zip_path="$dist_dir/$zip_name"
sums_path="$dist_dir/$sums_name"
ditto -c -k --sequesterRsrc --keepParent "$stage_dir" "$temp_zip"
[[ -s "$temp_zip" ]] || fail "ditto did not create a non-empty archive."

archive_entries="$temp_root/archive-entries.txt"
unzip -Z1 "$temp_zip" > "$archive_entries"
for required in \
    "$package_name/SLKTR.app/Contents/MacOS/slktr" \
    "$package_name/SLKTR.app/Contents/Info.plist" \
    "$package_name/SLKTR.app/Contents/Resources/SLKTR.icns" \
    "$package_name/SLKTR.app/Contents/Resources/Manual.html" \
    "$package_name/SLKTR.app/Contents/Resources/Library/CREDITS.txt" \
    "$package_name/SLKTR.app/Contents/Resources/Library/PADS.md" \
    "$package_name/SLKTR.app/Contents/Resources/Library/PRESETS.md" \
    "$package_name/slktr-cli" \
    "$package_name/slktr-mcp" \
    "$package_name/LICENSE" \
    "$package_name/Manual.html" \
    "$package_name/README.md" \
    "$package_name/CHANGELOG.md"; do
    grep -Fxq "$required" "$archive_entries" || fail "Archive missing expected entry: $required"
done
mv -f "$temp_zip" "$zip_path"

(
    cd "$dist_dir"
    shasum -a 256 "$zip_name" > "$sums_name"
)
hash="$(awk '{print $1}' "$sums_path")"
[[ -n "$hash" ]] || fail "Could not compute SHA-256 checksum."

echo ""
echo "Package:  $zip_path"
echo "Size:     $(wc -c < "$zip_path" | tr -d ' ') bytes"
echo "SHA256:   $hash"
echo "Library:  ${#preset_names[@]} presets, $hashes_count FLACs"
echo "Checksums: $sums_path"
