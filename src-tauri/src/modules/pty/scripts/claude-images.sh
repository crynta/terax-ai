# Temporary Claude compatibility for the initial native PTY only.
# Keep the environment of the shell (including ssh and tmux) clean.
if [[ ${TERAX_DIRECT_IMAGES-} == 1 ]]; then
  unset TERAX_DIRECT_IMAGES
  if { [[ -n ${ZSH_VERSION-} ]] && [[ $(whence -w claude) == 'claude: command' ]]; } ||
     { [[ -n ${BASH_VERSION-} ]] && [[ $(type -t claude) == file ]]; }; then
    function claude {
      if [[ -t 0 && -t 1 && ${TERM-} == xterm-256color &&
            -z ${CLAUDE_CODE_FORCE_TERMINAL_IMAGES+x} &&
            -z ${TERAX_MANAGED_WORKER-}${TMUX-}${STY-}${ZELLIJ-}${ZELLIJ_SESSION_NAME-} &&
            -z ${SSH_CONNECTION-}${SSH_CLIENT-}${SSH_TTY-} ]]; then
        CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1 command claude "$@"
      else
        command claude "$@"
      fi
    }
  fi
fi
:
