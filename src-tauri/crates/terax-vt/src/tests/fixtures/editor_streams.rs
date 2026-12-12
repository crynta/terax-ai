// Captured on a 40x8 xterm-256color PTY, in an isolated home, using Apple Vim
// 9.1 (-Nu NONE -N) and Neovim 0.12.2 (-u NONE). Both ran with
// -i NONE -n --noplugin, opened corpus.txt and exited via :q!.
// The Neovim PTY answered primary DA, DSR and background color queries.

pub(super) const VIM_START: &[u8] = include_bytes!("vim-start.vt");

pub(super) const VIM_EXIT: &[u8] = include_bytes!("vim-exit.vt");

pub(super) const NVIM_START: &[u8] = include_bytes!("nvim-start.vt");

pub(super) const NVIM_EXIT: &[u8] = include_bytes!("nvim-exit.vt");
