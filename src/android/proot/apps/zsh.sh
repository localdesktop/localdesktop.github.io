# Zsh with starship, completion, suggestions, colors and the symbols of Nerd Fonts.
# Runs after `TOOLS` of apps.rs, as root, where `zshrc` prints the file next to this.

upgrade
pacman -S --needed --asdeps zsh zsh-completions zsh-autosuggestions zsh-syntax-highlighting \
    starship fzf ttf-nerd-fonts-symbols-mono

share=usr/share/localdesktop/zsh
install -d files/$share
zshrc > files/$share/zshrc
# What Starship itself offers for Nerd Fonts, with more time, as PRoot makes files and programs slow, and
# the symbol of Linux, which it only shows when asked.
{
    printf '%s\n' '# Written by Local Desktop. For your own, copy it to ~/.config/starship.toml.' \
        'scan_timeout = 500' 'command_timeout = 2000' ''
    starship preset nerd-font-symbols
    printf '\n[os]\ndisabled = false\n'
} > files/$share/starship.toml

# The shell from before, for when this goes. Another install keeps it.
before=$(cat /$share/before 2> /dev/null || getent passwd "$user" | cut -d: -f7)
echo "$before" > files/$share/before

# With `pacman -R`, a terminal would have no shell to start.
cat > files/.INSTALL <<END
pre_remove() {
    case \$(getent passwd "$user" | cut -d: -f7) in
        */zsh) usermod -s "$before" "$user" ;;
    esac
}
END
pack localdesktop-zsh 2 "Zsh, set up by Local Desktop" "" zsh zsh-completions zsh-autosuggestions \
    zsh-syntax-highlighting starship fzf ttf-nerd-fonts-symbols-mono

home=$(getent passwd "$user" | cut -d: -f6)
# The first start collects all completions, which takes a while: better now than in a terminal.
runuser -u "$user" -- env HOME="$home" USER="$user" zsh -fic ". /$share/zshrc" < /dev/null || true

# A file of the user stays as it is.
if [ ! -e "$home/.zshrc" ]; then
    printf '%s\n' ". /$share/zshrc" '# Your own settings go below.' |
        runuser -u "$user" -- tee "$home/.zshrc"
elif ! grep -q "$share/zshrc" "$home/.zshrc"; then
    echo "==> There is a .zshrc already. To use this setup, add to it: . /$share/zshrc"
fi
usermod -s /usr/bin/zsh "$user"
