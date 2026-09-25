#!/usr/bin/env bash
# Rebuild ../vim-movement-checklist.md from the installed vim/nvim and the checked-in specs.
set -euo pipefail
cd "$(dirname "$0")"

nvim_rt="$(nvim --clean --headless -c 'lua io.stdout:write(vim.env.VIMRUNTIME)' -c q)"
vim_rt="$(vim --clean -es -c 'put =$VIMRUNTIME' -c '%p' -c 'qa!' | grep -m1 '^/')"

python3 parse_index.py "$nvim_rt/doc/index.txt" > nvim.json
python3 parse_index.py "$vim_rt/doc/index.txt" > vim.json
nvim --clean --headless -l dump_defaults.lua > nvim_defaults.tsv
OUT=vim_opts.txt vim --clean -es -S opts.vim
OUT=nvim_opts.txt nvim --clean --headless -S opts.vim
nvim --clean --headless -l probe.lua specs.json 2>/dev/null \
    | python3 -c 'import json, sys; json.dump(json.load(sys.stdin), sys.stdout, indent=1, sort_keys=True)' \
    > results.json

python3 classify.py > /dev/null
python3 gen.py > /dev/null
python3 compose.py
