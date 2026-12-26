# Run once after the user's config. Never installed into fish's conf.d.
if command -q claude; and not functions -q claude
    function claude
        if isatty stdin; and isatty stdout; and test "$TERM" = xterm-256color; and not set -q CLAUDE_CODE_FORCE_TERMINAL_IMAGES; and not set -q TERAX_MANAGED_WORKER; and not set -q TMUX; and not set -q STY; and not set -q ZELLIJ; and not set -q ZELLIJ_SESSION_NAME; and not set -q SSH_CONNECTION; and not set -q SSH_CLIENT; and not set -q SSH_TTY
            set -lx CLAUDE_CODE_FORCE_TERMINAL_IMAGES 1
            command claude $argv
        else
            command claude $argv
        end
    end
end
