# Doge Shell (`dogesh`)

A simple, beginner-friendly Linux shell written in Rust with fish-like inline command autosuggestions, automatic distro/package-manager detection, plain-English commands, and smart once-per-terminal `sudo` handling.

## Highlights

- **ASCII startup logo** — Doge Shell's banner is shown whenever you launch an interactive `dogesh` session.
- **Fish-like autosuggestions & syntax highlighting** — colored prompt with status-aware `❯` arrow, live command/pipe/string/flag highlighting, and gray inline suggestions from your history, friendly commands, aliases, and built-ins (accept with `→` / `End` or word-by-word with `Ctrl+→`).
- **Pipelines (`|`)** — pipe any built-in or external command cleanly, e.g. `commands | grep alias` or `apps | grep firefox` (`grep` defaults to `--color=auto`).
- **`explain <cmd>`** — plain-English explanation of built-ins, aliases, distro commands (including `el` alternates), and external programs.
- **`fix [cmd]`** — smart local troubleshooter that automatically analyzes your last failed command when run bare (or replaces it with a different command you type after `fix`), detects package misspellings against your real package DB (e.g. `fix install pthon` → suggests `install python`), suggests `forcedelete` for blocked `delete` commands, and catches command typos (`fix lits` → `list`).
- **`/update`** — updates Doge Shell itself through your package manager; interactive sessions check for a newer published version at startup and show a notification with the `/update` option.
- **First-run system detection** — reads `/etc/os-release` and probes installed package managers (`apt`, `dnf`, `pacman`, `yay`/`paru`, `zypper`, `apk`, `xbps`), storing mappings in `~/.dogesh_system`.
- **Universal package & power commands** with optional `el` alternate prefix. Any command may be prefixed with `el`; the prefix is ignored unless that command has an alternate variation:
  - `install <pkg>` (`el install` → `yay -S` on Arch; plain `install` when no alternate exists)
  - `remove <pkg>` (`el remove` → `yay -R` on Arch)
  - `update`, `upgrade`, `search <pkg>`, `info <pkg>`, `cleanup`, `installed`
  - `restart` (`sudo systemctl reboot`), `shutdown` (`sudo systemctl poweroff`)
- **Friendly everyday aliases** (editable in `~/.dogeshrc`, reload with `reload`, inspect all with `commands`):
  - **Navigation**: `go`, `back`, `up`, `up2`, `up3`, `home`, `where`, `list`, `listall`, `details`, `folder`, `open`
  - **Files**: `newfile`, `copy`, `move`, `rename`, `delete` (`rm -ri`), `forcedelete` (`rm -rf`)
  - **Text & search**: `print`, `read`, `edit`, `first`, `last`, `watchfile`, `findfile`, `findtext`, `count`, `compare`
  - **Archives**: `zip`, `unzip`, `pack`, `unpack`
  - **System & processes**: `services`, `startsvc`, `stopsvc`, `svcstatus`, `logs`, `apps`, `findapp`, `killapp`, `monitor`, `ram`, `disk`, `size`, `uptime`
  - **Network & helpers**: `download`, `fetch`, `myip`, `localip`, `ports`, `check`, `makeexec`, `me`, `cls`, `now`, `recent`, `config`, `reload`
- **Smart once-per-terminal `sudo`**:
  - Runs `sudo -v` once on interactive launch (never reads or stores your password) and keeps the TTY ticket alive until you close the terminal.
  - Commands still run as your normal user unless they need root.
  - On `Permission denied`, retries with `sudo` and remembers admin commands in `~/.dogesh_sudo_cmds` (manage with `nosudo`).
- **Built-ins & scripting**: `cd`, `pwd`, `exit`, `export`, `alias`, `echo`, `type`, `history`, `commands`, `nosudo`, `source` (`.`), quoting, `$VAR`/`${VAR}`/`$?`/`~`, `if`/`elif`/`else`/`fi`, `for`, `while`, and `$(...)`.

## Usage

```sh
dogesh              # start an interactive shell
dogesh -c <cmd>     # run a single command string
dogesh <file>       # run a script file
dogesh --detect     # re-detect your distro and package managers
```

## Configuration Environment Variables

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `DOGE_PROMPT` | `\u@\h:\w\$ ` | Prompt template (`\u`, `\h`, `\w`, `\W`, `\$`, `\?`, `\e`, `\n`) |
| `DOGE_PS2` | `> ` | Continuation prompt for multiline blocks |
| `DOGE_HISTFILE` | `~/.dogesh_history` | Persistent history path |
| `DOGE_SUDO_ON_START` | `1` | Set to `0` to skip the startup `sudo -v` prompt |
| `DOGE_SUDO_KEEPALIVE` | `1` | Set to `0` to disable background `sudo -n -v` refresh |
| `DOGE_AUTO_SUDO` | `1` | Set to `0` to disable automatic `Permission denied` retry |

## License

MIT
