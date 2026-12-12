#!/bin/sh
# Run install.sh with the programs of folder $1 in an empty home folder and
# check that a new terminal finds them.
set -eu

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/home" "$scratch/archive"
cp "$1/pellicula" "$1/pellicula-gui" "$(dirname -- "$0")/install.sh" "$scratch/archive"

export HOME="$scratch/home"
unset ZDOTDIR
if [ "$(uname)" = Darwin ]; then
    SHELL=/bin/zsh profile="$HOME/.zshrc"
else
    SHELL=/bin/bash profile="$HOME/.bashrc"
fi
export SHELL

sh "$scratch/archive/install.sh"
sh "$scratch/archive/install.sh" # a second time changes nothing
test "$(grep -c 'local/bin' "$profile")" = 1

cd /
found=$(env PATH=/usr/bin:/bin "$SHELL" -ic 'command -v pellicula && pellicula --version')
echo "$found"
case "$found" in
    "$HOME/.local/bin/pellicula"*"pellicula "[0-9]*) echo "ok: a new terminal finds pellicula" ;;
    *) exit 1 ;;
esac
