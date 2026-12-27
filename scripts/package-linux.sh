#!/usr/bin/env bash
# Build and package the Linux x86_64 release tarball.
#
#   --skip-build     reuse the existing release binaries
#   --skip-smoke     do not run the headless UI smoke test
#   --require-smoke  fail instead of skipping the smoke test when Vulkan is unavailable
#
# The binaries must not need a newer glibc than 2.35 (Ubuntu 22.04), the release baseline.
# To package for your own use on a newer distribution, raise the limit, for example:
#   SLKTR_MAX_GLIBC=2.39 bash scripts/package-linux.sh
set -euo pipefail

fail() {
    echo "error: $*" >&2
    exit 1
}

skip_build=0
smoke_mode=auto
for argument in "$@"; do
    case "$argument" in
        --skip-build)
            skip_build=1
            ;;
        --skip-smoke)
            smoke_mode=skip
            ;;
        --require-smoke)
            smoke_mode=require
            ;;
        *)
            fail "Unknown argument: $argument (supported: --skip-build, --skip-smoke, --require-smoke)"
            ;;
    esac
done

if [[ "$(uname -s)" != "Linux" ]]; then
    fail "This packaging script must run on Linux."
fi
if [[ "$(uname -m)" != "x86_64" ]]; then
    fail "This packaging script requires an x86_64 host."
fi
max_glibc="${SLKTR_MAX_GLIBC:-2.35}"
[[ "$max_glibc" =~ ^[0-9]+(\.[0-9]+)+$ ]] || fail "SLKTR_MAX_GLIBC must look like 2.35, got '$max_glibc'"
command -v objdump >/dev/null || fail "objdump not found (install binutils)."

# True when dotted version $1 is higher than $2, comparing each part as a number.
version_gt() {
    local -a left right
    local index
    IFS=. read -r -a left <<< "$1"
    IFS=. read -r -a right <<< "$2"
    for ((index = 0; index < ${#left[@]} || index < ${#right[@]}; index++)); do
        if ((10#${left[index]:-0} > 10#${right[index]:-0})); then
            return 0
        fi
        if ((10#${left[index]:-0} < 10#${right[index]:-0})); then
            return 1
        fi
    done
    return 1
}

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

package_name="SLKTR-${version}-linux-x64"
archive_name="${package_name}.tar.gz"
sums_name="SHA256SUMS-linux-x64.txt"
dist_dir="$repo_root/dist"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
[[ "$target_dir" == /* ]] || target_dir="$repo_root/$target_dir"
release_dir="$target_dir/release"
binary_names=(slktr slktr-cli slktr-mcp)

if [[ $skip_build -eq 0 ]]; then
    (cd "$repo_root" && cargo build --release --locked --workspace)
else
    echo "Skipping build (--skip-build)"
fi
for binary in "${binary_names[@]}"; do
    path="$release_dir/$binary"
    [[ -x "$path" ]] || fail "Release executable not found or not executable: $path"
    # ELF magic, and e_machine 0x3e (x86-64) at offset 18.
    header="$(od -An -v -tx1 -N20 "$path" | tr -d ' \n')"
    [[ "$header" == 7f454c46*3e00 ]] || fail "$binary is not an x86_64 ELF binary."
    symbols="$(objdump -T "$path")" || fail "objdump could not read the dynamic symbols of $binary"
    required_glibc=""
    while IFS= read -r candidate; do
        if [[ -z "$required_glibc" ]] || version_gt "$candidate" "$required_glibc"; then
            required_glibc="$candidate"
        fi
    done < <(grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' <<< "$symbols" | sed 's/^GLIBC_//' | sort -u)
    [[ -n "$required_glibc" ]] || fail "Found no GLIBC symbol versions in $binary"
    if version_gt "$required_glibc" "$max_glibc"; then
        fail "$binary needs GLIBC_$required_glibc, above the limit of $max_glibc. Build on Ubuntu 22.04, or set SLKTR_MAX_GLIBC to package for your own use."
    fi
    echo "Verified $binary needs at most GLIBC_$required_glibc (limit $max_glibc)"
done

temp_root="$(mktemp -d "${TMPDIR:-/tmp}/slktr-linux.XXXXXX")"
cleanup() {
    rm -rf "$temp_root"
}
trap cleanup EXIT

stage_dir="$temp_root/$package_name"
library_dir="$stage_dir/Library"
presets_dir="$library_dir/Presets"
mkdir -p "$presets_dir" "$dist_dir"

echo "Packaging SLKTR $version for Linux x86_64"

for binary in "${binary_names[@]}"; do
    install -m 755 "$release_dir/$binary" "$stage_dir/$binary"
done
for tool in slktr-cli slktr-mcp; do
    # slktr-mcp prints its version to stderr: stdout is reserved for its protocol.
    tool_version="$("$stage_dir/$tool" --version 2>&1)" || fail "$tool --version failed: $tool_version"
    [[ "$tool_version" == "$tool $version" ]] \
        || fail "Expected '$tool $version' from --version, got '$tool_version'"
    echo "Verified $tool_version"
done

# Copy verified preset audio from the checked-in manifests into Library, next to the executables.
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
        actual_sha="$(sha256sum "$destination" | awk '{print $1}')"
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

staged_files_before="$temp_root/staged-before-smoke.txt"
find "$stage_dir" -type f -print | sed "s|^$stage_dir/||" | LC_ALL=C sort > "$staged_files_before"

# The headless renderer still needs a Vulkan loader and driver (a GPU or Mesa's lavapipe).
vulkan_available() {
    [[ -n "${VK_ICD_FILENAMES:-}${VK_DRIVER_FILES:-}" ]] && return 0
    local ldconfig_bin
    ldconfig_bin="$(command -v ldconfig || echo /sbin/ldconfig)"
    "$ldconfig_bin" -p 2>/dev/null | grep -F 'libvulkan.so.1' >/dev/null || return 1
    compgen -G '/usr/share/vulkan/icd.d/*.json' >/dev/null \
        || compgen -G '/usr/local/share/vulkan/icd.d/*.json' >/dev/null \
        || compgen -G '/etc/vulkan/icd.d/*.json' >/dev/null
}

smoke_result="passed"
if [[ "$smoke_mode" == "skip" ]]; then
    smoke_result="skipped (--skip-smoke)"
elif ! vulkan_available; then
    [[ "$smoke_mode" != "require" ]] \
        || fail "No Vulkan loader and driver found (install libvulkan1 and mesa-vulkan-drivers)."
    smoke_result="skipped (no Vulkan loader and driver; install libvulkan1 and mesa-vulkan-drivers)"
else
    # Isolation smoke test: launch from /tmp with a clean HOME and XDG_CONFIG_HOME, so the
    # sample kit can only come from Library next to the executable.
    smoke_root="$temp_root/smoke"
    smoke_png="$smoke_root/smoke.png"
    mkdir -p "$smoke_root/home" "$smoke_root/config"
    smoke_status=0
    (
        cd /tmp
        unset APPDATA SLKTR_IPC_ENDPOINT SLKTR_IPC_TCP SLKTR_IPC_TOKEN
        HOME="$smoke_root/home" \
        XDG_CONFIG_HOME="$smoke_root/config" \
        SLKTR_SAMPLE_KIT=1 \
        timeout --kill-after=5 120 "$stage_dir/slktr" --snap "$smoke_png" --size 1600x960 --scale 1
    ) || smoke_status=$?
    [[ $smoke_status -ne 124 ]] || fail "Isolation smoke test timed out after 120 seconds"
    [[ $smoke_status -eq 0 ]] || fail "Isolation smoke test exited with code $smoke_status"
    [[ -s "$smoke_png" ]] || fail "Isolation smoke test did not write a non-empty snapshot: $smoke_png"
fi

staged_files_after="$temp_root/staged-after-smoke.txt"
find "$stage_dir" -type f -print | sed "s|^$stage_dir/||" | LC_ALL=C sort > "$staged_files_after"
if ! diff -u "$staged_files_before" "$staged_files_after"; then
    fail "Isolation smoke test changed files in the staged package."
fi
echo "Isolation smoke test $smoke_result"

# Fixed modes, whatever the umask or the checkout's file system says.
find "$stage_dir" -type d -exec chmod u=rwx,go=rx,g-s {} +
find "$stage_dir" -type f -exec chmod 644 {} +
for binary in "${binary_names[@]}"; do
    chmod 755 "$stage_dir/$binary"
done

temp_archive="$temp_root/$archive_name"
archive_path="$dist_dir/$archive_name"
sums_path="$dist_dir/$sums_name"
tar -C "$temp_root" --sort=name --owner=0 --group=0 --numeric-owner -czf "$temp_archive" "$package_name"
[[ -s "$temp_archive" ]] || fail "tar did not create a non-empty archive."

# Exactly the staged files, nothing else.
archive_files="$temp_root/archive-files.txt"
tar -tzf "$temp_archive" | grep -v '/$' | sed "s|^$package_name/||" | LC_ALL=C sort > "$archive_files"
diff -u "$staged_files_before" "$archive_files" || fail "Archive contents differ from the staged files."
for required in "${binary_names[@]}" Library/CREDITS.txt Library/PADS.md Library/PRESETS.md \
    LICENSE Manual.html README.md CHANGELOG.md; do
    grep -Fxq "$required" "$archive_files" || fail "Archive missing expected entry: $required"
done

# Directories and programs are 755, every other file is 644.
archive_listing="$temp_root/archive-listing.txt"
LC_ALL=C tar --numeric-owner -tvzf "$temp_archive" > "$archive_listing"
awk -v top="$package_name/" '
    BEGIN {
        program[top "slktr"] = 1
        program[top "slktr-cli"] = 1
        program[top "slktr-mcp"] = 1
    }
    {
        name = $0
        for (field = 0; field < 5; field++) sub(/^[^ ]+ +/, "", name)
        if (substr($1, 1, 1) == "d") want = "drwxr-xr-x"
        else if (name in program) want = "-rwxr-xr-x"
        else want = "-rw-r--r--"
        if ($1 != want) {
            print "wrong mode " $1 " (expected " want "): " name
            wrong = 1
        }
    }
    END { exit wrong }
' "$archive_listing" >&2 || fail "Archive has wrong file modes."
mv -f "$temp_archive" "$archive_path"

(
    cd "$dist_dir"
    sha256sum "$archive_name" > "$sums_name"
)
hash="$(awk '{print $1}' "$sums_path")"
[[ -n "$hash" ]] || fail "Could not compute SHA-256 checksum."

echo ""
echo "Package:  $archive_path"
echo "Size:     $(wc -c < "$archive_path" | tr -d ' ') bytes"
echo "SHA256:   $hash"
echo "Library:  ${#preset_names[@]} presets, $hashes_count FLACs"
echo "Smoke:    $smoke_result"
echo "Checksums: $sums_path"
