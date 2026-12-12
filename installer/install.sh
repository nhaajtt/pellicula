#!/bin/sh
# Install pellicula and pellicula-gui for the current user, in ~/.local/bin,
# and put that folder on the PATH of new terminals. Needs no root.
# To uninstall, delete the two programs from ~/.local/bin.
set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
bin="$HOME/.local/bin"

mkdir -p "$bin"
for program in pellicula pellicula-gui; do
    # Moved into place, so that a running copy does not block an update.
    cp "$here/$program" "$bin/.$program.new"
    chmod 755 "$bin/.$program.new"
    mv -f "$bin/.$program.new" "$bin/$program"
done
echo "installed pellicula and pellicula-gui in $bin"

# The text is for the profile, which expands it when a terminal opens.
# shellcheck disable=SC2016
line='export PATH="$HOME/.local/bin:$PATH"'
case "${SHELL##*/}" in
    zsh) profile="${ZDOTDIR:-$HOME}/.zshrc" ;;
    bash)
        profile="$HOME/.bashrc"
        # Terminals on macOS open login shells, which skip .bashrc.
        if [ "$(uname)" = Darwin ]; then
            profile="$HOME/.bash_profile"
            [ -e "$profile" ] || [ ! -e "$HOME/.profile" ] || profile="$HOME/.profile"
        fi
        ;;
    fish)
        profile="$HOME/.config/fish/conf.d/pellicula.fish"
        # shellcheck disable=SC2016
        line='fish_add_path -g "$HOME/.local/bin"'
        mkdir -p "$(dirname -- "$profile")"
        ;;
    *) profile="$HOME/.profile" ;;
esac

case ":$PATH:" in
    *":$bin:"*) echo "type pellicula to start" ;;
    *)
        if ! grep -qsxF "$line" "$profile"; then
            printf '\n%s\n' "$line" >>"$profile"
            echo "added $bin to the PATH in $profile"
        fi
        echo "open a new terminal and type pellicula"
        ;;
esac

if ! command -v ffmpeg >/dev/null 2>&1; then
    echo "FFmpeg is needed too. Install it with your package manager, for example:"
    if [ "$(uname)" = Darwin ]; then
        echo "  brew install ffmpeg yt-dlp"
    else
        echo "  sudo apt install ffmpeg yt-dlp"
    fi
fi
