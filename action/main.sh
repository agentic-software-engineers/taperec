#!/usr/bin/env bash
# Records tapes on a macOS runner. Inputs arrive as INPUT_* variables.
set -euo pipefail

readonly REPO=agentic-software-engineers/taperec
# The desktop picture a fresh macOS shows.
readonly MACOS_DESKTOP=/System/Library/CoreServices/DefaultDesktop.heic

# Reports an error to the workflow and stops.
bail() {
    echo "::error::$*" >&2
    exit 1
}

# Accepts macOS, the platform taperec drives.
require_mac() {
    [ "${RUNNER_OS:-}" = macOS ] || bail "taperec records on macOS runners, not ${RUNNER_OS:-unknown}"
}

# Prints the Rust target triple for a runner architecture, e.g. ARM64.
target_triple() {
    # Map the runner architecture to its Rust target
    case "${1:-}" in
        ARM64) echo aarch64-apple-darwin ;;
        X64) echo x86_64-apple-darwin ;;
        *) bail "taperec builds for ARM64 and X64 Macs, not ${1:-unknown}" ;;
    esac
}

# Runs a command, stopping it after a number of seconds.
limited() {
    perl -e 'alarm shift; exec @ARGV' "$@"
}

# Prints the files each newline-separated glob matches, in glob order.
tapes_from() {
    local pattern matches
    # Expand each non-empty glob line
    while IFS= read -r pattern; do
        [ -n "$pattern" ] || continue
        matches=$(compgen -G "$pattern" | sort) || bail "no tape matches $pattern"
        printf '%s\n' "$matches"
    done <<<"$1"
}

# Prints the package version from a Cargo manifest.
crate_version() {
    sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -n 1
}

# Prints the release asset name for a version and target triple.
asset_name() {
    printf 'taperec-%s-%s.tar.gz\n' "$1" "$2"
}

# Prints a file's SHA-256 with whichever tool the system has.
sha256_of() {
    # Prefer shasum, which macOS ships
    if command -v shasum >/dev/null; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        # Use sha256sum elsewhere
        sha256sum "$1" | cut -d ' ' -f 1
    fi
}

# Checks a file against the hash in a `<hash>  <name>` checksum file.
verify_sha256() {
    local expected
    expected=$(cut -d ' ' -f 1 <"$2")
    [ "$(sha256_of "$1")" = "$expected" ] || bail "checksum mismatch for $(basename "$1")"
}

# The ffmpeg release Intel runners take from evermeet.cx, the static macOS build ffmpeg.org links. Its archives are
# signed with the key 20F6 EA3E 0CFD 6B4C 5344 7A73 476C 4B61 1A66 0874 and pinned here by their checksums.
readonly INTEL_FFMPEG_VERSION=9.1
readonly INTEL_FFMPEG_SHA256=9962f7b3c01af9ac89673c91df9ef998343a280ac0857c295e2d2a301820598a
readonly INTEL_FFPROBE_SHA256=fe81b028c213d6387a5c6b315692b3ceddcd31eb6dae55bbcae257a862573918

# The directory the pinned downloads are kept in between runs, which the action caches.
readonly DOWNLOADS="$HOME/Library/Caches/taperec"

# Unpacks the pinned static ffmpeg and ffprobe for Intel into a directory, each checked against its checksum.
# Archives already kept in the downloads directory are used as they are, and only missing ones are fetched.
fetch_intel_ffmpeg() {
    local bin=$1 downloads=$2 tool expected archive
    mkdir -p "$downloads"
    # Fetch, check and unpack each tool
    for tool in ffmpeg ffprobe; do
        archive="$downloads/$tool-$INTEL_FFMPEG_VERSION.zip"
        expected=$INTEL_FFMPEG_SHA256
        # Compare ffprobe against its own checksum
        if [ "$tool" = ffprobe ]; then
            expected=$INTEL_FFPROBE_SHA256
        fi
        # Fetch the archive when none is kept, or the kept one differs from the pinned build
        if [ ! -f "$archive" ] || [ "$(sha256_of "$archive")" != "$expected" ]; then
            curl --proto '=https' --tlsv1.2 -fsSL --retry 5 -o "$archive" \
                "https://evermeet.cx/ffmpeg/$tool-$INTEL_FFMPEG_VERSION.zip"
        fi
        [ "$(sha256_of "$archive")" = "$expected" ] || bail "checksum mismatch for $(basename "$archive")"
        unzip -q -o "$archive" "$tool" -d "$bin"
    done
}

# Installs the tools taperec drives the desktop and encodes video with into a directory on the PATH: ffmpeg from
# Homebrew on Apple silicon, and from evermeet.cx's static build on Intel, which Homebrew builds from source.
install_tools() {
    local target=$1 bin=$2
    # Take the static ffmpeg on Intel and Homebrew's elsewhere
    if [ "$target" = x86_64-apple-darwin ]; then
        fetch_intel_ffmpeg "$bin" "$DOWNLOADS"
        HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install displayplacer
    else
        HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install ffmpeg displayplacer
    fi
    PATH="$bin:$PATH" ffmpeg -version | head -n 1
    brew list --versions displayplacer
}

# Downloads and verifies the release binaries for a version and target into a directory.
fetch_binaries() {
    local version=$1 target=$2 bin=$3 asset url
    asset=$(asset_name "$version" "$target")
    url="https://github.com/$REPO/releases/download/v$version"
    # Fetch the asset and its checksum
    for file in "$asset" "$asset.sha256"; do
        curl --proto '=https' --tlsv1.2 -fsSL --retry 5 -o "$RUNNER_TEMP/$file" "$url/$file"
    done
    verify_sha256 "$RUNNER_TEMP/$asset" "$RUNNER_TEMP/$asset.sha256"
    # Unpack the whole release, so an older release brings the tools its binary calls
    tar -xzf "$RUNNER_TEMP/$asset" -C "$bin"
}

# Builds the binaries for a target from the action's own source into a directory.
build_from_source() {
    local source=$1 target=$2 bin=$3 arch
    (cd "$source" && rustup target add "$target")
    cargo build --release --locked --target "$target" --manifest-path "$source/Cargo.toml"
    cp "$source/target/$target/release/taperec" "$bin/"
    arch=${target%%-*}
    [ "$arch" != aarch64 ] || arch=arm64
    local desktop=(-c release --package-path "$source/tools/desktop" --arch "$arch")
    swift build "${desktop[@]}"
    cp "$(swift build "${desktop[@]}" --show-bin-path)/taperec-desktop" "$bin/"
}

# Prints the path of an installed app by name, e.g. Terminal.
app_path() {
    local dir
    # Search the app folders in order
    for dir in /Applications /System/Applications /System/Applications/Utilities; do
        # Print the first match
        if [ -d "$dir/$1.app" ]; then
            printf '%s\n' "$dir/$1.app"
            return
        fi
    done
    bail "no app named $1"
}

# Tells whether a target's runners need the icon agent fixed.
crashing_icon_agent() {
    [ "$1" = x86_64-apple-darwin ]
}

# Restarts the per-user icon agent with Metal errors set to logging, so it carries on past the missing slice of
# its shader archive for the runner's paravirtualized GPU. RenderBox then compiles the shader, and app icons
# render (actions/runner-images#14751).
icon_agent_fix() {
    local name=com.apple.iconservices.iconservicesagent plist label
    plist="${TMPDIR:-/tmp}/taperec-$name.plist"
    label="gui/$(id -u)/$name"
    plutil -convert xml1 -o "$plist" "/System/Library/LaunchAgents/$name.plist" ||
        bail "could not copy the icon agent's definition"
    plutil -remove EnvironmentVariables "$plist" 2> /dev/null || true
    plutil -insert EnvironmentVariables -json '{"MTL_ERROR_MODE":"nslog"}' "$plist" ||
        bail "could not set the icon agent's environment"
    limited 30 launchctl bootout "$label" || true
    limited 30 launchctl enable "$label" || bail "could not enable the icon agent"
    limited 30 launchctl bootstrap "gui/$(id -u)" "$plist" || bail "could not restart the icon agent"
}

# Waits up to a minute for a Dock other than the given pid to list its items, keeping a screenshot on timeout.
wait_for_dock() {
    local out=$1 old=$2 _
    # Poll once a second for a minute
    for _ in $(seq 60); do
        # Stop once a new Dock lists its items
        if [ "$(pgrep -x Dock)" != "$old" ] && limited 10 taperec-desktop dock >/dev/null 2>&1; then
            return
        fi
        sleep 1
    done
    mkdir -p "$out"
    screencapture -x "$out/dock-failshot.png" || true
    bail "the Dock did not come back after restarting"
}

# Accepts a wallpaper: empty for macOS's desktop picture, a #rrggbb color or an image path.
check_wallpaper() {
    # Accept an empty value, a #rrggbb color or an existing file
    case $1 in
        "") ;;
        \#*) [[ $1 =~ ^#[0-9a-fA-F]{6}$ ]] || bail "the wallpaper color $1 is not #rrggbb" ;;
        *) [ -f "$1" ] || bail "no wallpaper image at $1" ;;
    esac
}

# Writes a wallpaper as a 1920x1080 PNG. sips decodes every image format macOS shows, and the image fills the
# screen, cropped around its centre.
write_wallpaper() {
    local value=$1 out=$2
    check_wallpaper "$value"
    # Draw a color, or decode an image and fill the screen with it
    case $value in
        \#*)
            ffmpeg -loglevel error -y -f lavfi -i "color=c=0x${value#\#}:s=1920x1080" -frames:v 1 "$out" ;;
        *)
            sips -s format png "${value:-$MACOS_DESKTOP}" --out "$out.decoded.png" > /dev/null
            ffmpeg -loglevel error -y -i "$out.decoded.png" \
                -vf "scale=1920:1080:force_original_aspect_ratio=increase,crop=1920:1080" -frames:v 1 "$out" ;;
    esac
}

# Sets a 1920x1080 screen, stopping when the screen reports another size.
set_screen() {
    local id bounds
    id=$(displayplacer list | awk '/^Persistent screen id:/ { print $4; exit }')
    displayplacer "id:$id res:1920x1080 scaling:off"
    bounds=$(osascript -e 'tell application "Finder" to get bounds of window of desktop')
    [ "$bounds" = "0, 0, 1920, 1080" ] || bail "the screen is $bounds, expected 0, 0, 1920, 1080"
}

# Sets the desktop picture for a wallpaper value: empty, a #rrggbb color or an image path.
set_wallpaper() {
    local wallpaper="$RUNNER_TEMP/taperec-wallpaper.png"
    write_wallpaper "$1" "$wallpaper"
    osascript -e 'on run argv' \
        -e 'tell application "System Events" to tell every desktop to set picture to POSIX file (item 1 of argv)' \
        -e 'end run' "$wallpaper"
}

# Sets the preferences a recording relies on: motion and transparency as a Mac has them by default, a wallpaper click
# that leaves the windows in place, and Safari drawing whole pages with only the typed address in its address bar.
set_preferences() {
    # Show motion and transparency as a Mac does by default, which the runner image turns down
    defaults write com.apple.universalaccess reduceMotion -bool false ||
        echo "::warning::taperec keeps the runner's reduced motion"
    defaults write com.apple.universalaccess reduceTransparency -bool false ||
        echo "::warning::taperec keeps the runner's reduced transparency"

    # Let a click on the wallpaper select it instead of sweeping every window aside
    defaults write com.apple.WindowManager EnableStandardClickToShowDesktop -bool false
    killall WindowManager || true

    # Draw Safari's pages in software, as GraphicsLayer accelerated drawing paints only their backgrounds on a
    # hosted Mac, through the WebKit preference Safari reads with its WebKitDebug prefix
    defaults write com.apple.Safari WebKitDebugAcceleratedDrawingEnabled -bool false
    # Keep Safari's address bar to what a tape types, with search and Safari suggestions off
    defaults write com.apple.Safari SuppressSearchSuggestions -bool true
    defaults write com.apple.Safari UniversalSearchEnabled -bool false
}

# Fills the Dock with exactly the apps named one per line, then waits for it to list them.
set_dock() {
    local dock=$1 out=$2 app old
    defaults write com.apple.dock persistent-apps -array
    defaults write com.apple.dock show-recents -bool false
    # Add each named app to the Dock
    while IFS= read -r app; do
        [ -n "$app" ] || continue
        defaults write com.apple.dock persistent-apps -array-add \
            "<dict><key>tile-data</key><dict><key>file-data</key><dict><key>_CFURLString</key><string>$(app_path "$app")</string><key>_CFURLStringType</key><integer>0</integer></dict></dict></dict>"
    done <<<"$dock"
    old=$(pgrep -x Dock)
    killall Dock
    wait_for_dock "$out" "$old"
}

# Sets a 1920x1080 screen, a wallpaper, the preferences a recording relies on, and a Dock holding exactly the given
# apps.
prepare_desktop() {
    local dock=$1 target=$2 out=$3 background=$4
    # Fix the icon agent on runners where it crashes
    if crashing_icon_agent "$target"; then
        icon_agent_fix
    fi
    set_screen
    set_wallpaper "$background"
    set_preferences
    set_dock "$dock" "$out"
}

# Prints where a tape's failure screenshot goes: its file name without the extension.
failshot_path() {
    local name
    name=$(basename "$2")
    printf '%s/%s-failshot.png\n' "$1" "${name%.*}"
}

# Records each tape into a directory and lists the videos as the action's output.
render() {
    local out=$1 tape
    mkdir -p "$out"
    # Record each tape, with a failure screenshot beside its video
    while IFS= read -r tape; do
        taperec "$tape" --out-dir "$out" --failshot "$(failshot_path "$out" "$tape")" \
            --recorder "${INPUT_RECORDER:-auto}"
    done <<<"$2"
    {
        echo "videos<<TAPEREC_VIDEOS"
        find "$out" -maxdepth 1 -name '*.mp4' | sort
        echo "TAPEREC_VIDEOS"
    } >>"$GITHUB_OUTPUT"
}

# Puts the tools on the PATH, for this script and for the job's later steps alike.
share_tools() {
    local bin=$1
    export PATH="$bin:$PATH"
    echo "$bin" >>"$GITHUB_PATH"
}

main() {
    require_mac
    [ -n "${INPUT_TAPES:-}" ] || bail "the tapes input is required"
    local tapes target bin tape
    tapes=$(tapes_from "$INPUT_TAPES")
    target=$(target_triple "${RUNNER_ARCH:-}")
    bin="$RUNNER_TEMP/taperec-bin"
    mkdir -p "$bin"
    install_tools "$target" "$bin"
    # Build from the action's own source when asked
    if [ "${INPUT_FROM_SOURCE:-false}" = true ]; then
        build_from_source "$GITHUB_ACTION_PATH" "$target" "$bin"
    else
        # Fetch the released binaries of the action's version
        fetch_binaries "$(crate_version "$GITHUB_ACTION_PATH/Cargo.toml")" "$target" "$bin"
    fi
    share_tools "$bin"
    taperec --version
    # Check every tape before touching the desktop
    local -a list=()
    # Gather the tapes into an array
    while IFS= read -r tape; do list+=("$tape"); done <<<"$tapes"
    taperec check "${list[@]}" || bail "a tape is invalid"
    check_wallpaper "${INPUT_WALLPAPER:-}"
    prepare_desktop "${INPUT_LAUNCHERS:-}" "$target" "${INPUT_OUT_DIR:-taperec}" "${INPUT_WALLPAPER:-}"
    render "${INPUT_OUT_DIR:-taperec}" "$tapes"
}

# Run when executed directly, so tests can source the functions
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    main "$@"
fi
