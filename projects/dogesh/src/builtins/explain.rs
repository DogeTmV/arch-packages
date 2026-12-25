use crate::builtins::is_builtin;
use crate::shell::ShellState;
use crate::sys_detect::find_executable_in_path;
use std::io::Write;
use std::process::{Command, Stdio};

pub fn run(args: &[String], state: &ShellState, out: &mut dyn Write) -> i32 {
    let Some(name) = args.first() else {
        let _ = writeln!(
            out,
            "\x1b[1;36mexplain\x1b[0m — explains what any command does in plain English."
        );
        let _ = writeln!(out, "Usage: explain <command>");
        let _ = writeln!(out, "Examples: explain install | explain el | explain delete | explain grep");
        return 0;
    };

    let _ = writeln!(out, "\x1b[1;36m{name}\x1b[0m");

    if let Some(desc) = builtin_description(name) {
        let _ = writeln!(out, "  \x1b[1mWhat it does:\x1b[0m {desc}");
    }

    if let Some(cmd) = state.system.resolve(false, name) {
        let _ = writeln!(out, "  \x1b[1mRuns:\x1b[0m         {}", cmd.join(" "));
        if let Some(alt) = state.system.alt_commands.get(name) {
            let _ = writeln!(
                out,
                "  \x1b[1mWith `el`:\x1b[0m    {} \x1b[90m(e.g. `el {name} ...`)\x1b[0m",
                alt.join(" ")
            );
        }
        return 0;
    }

    if let Some(alias_val) = state.aliases.get(name) {
        let _ = writeln!(out, "  \x1b[1mRuns:\x1b[0m         {alias_val} \x1b[90m(alias)\x1b[0m");
        return 0;
    }

    if is_builtin(name) || name == "el" {
        let _ = writeln!(out, "  \x1b[1mType:\x1b[0m         Doge Shell built-in");
        return 0;
    }

    // Fallback: look up external executable in PATH and try `whatis`.
    let path_var = state.get_var("PATH").unwrap_or("");
    if let Some(exe) = find_executable_in_path(name, path_var) {
        let _ = writeln!(out, "  \x1b[1mExecutable:\x1b[0m   {}", exe.display());
        if let Some(summary) = whatis_summary(name) {
            let _ = writeln!(out, "  \x1b[1mSummary:\x1b[0m      {summary}");
        } else {
            let _ = writeln!(
                out,
                "  \x1b[90mTip: try `man {name}` or `{name} --help` for full details.\x1b[0m"
            );
        }
        return 0;
    }

    if builtin_description(name).is_none() {
        eprintln!("dogesh: explain: unknown command `{name}` \x1b[90m(try `fix {name}`)\x1b[0m");
        return 1;
    }
    0
}

fn whatis_summary(name: &str) -> Option<String> {
    let output = Command::new("whatis")
        .arg(name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

fn builtin_description(name: &str) -> Option<&'static str> {
    let desc = match name {
        // Distro/friendly commands
        "install" => "Installs a software package using your distro's package manager (automatically runs with sudo if needed).",
        "remove" => "Uninstalls a software package using your distro's package manager.",
        "update" => "Refreshes your local list of available software packages and versions.",
        "upgrade" => "Upgrades all installed software packages on your system.",
        "search" => "Searches your package manager for software matching a keyword.",
        "info" => "Shows details (version, size, description) about a package.",
        "cleanup" => "Cleans up unused package cache or orphan packages to free disk space.",
        "installed" => "Lists packages currently installed on your system.",
        "restart" => "Reboots your computer immediately using systemd.",
        "shutdown" => "Powers off your computer safely using systemd.",
        "el" => "Alternate-command prefix. On Arch, switches `install`/`remove`/`update`/`upgrade` from pacman to yay (or paru). Ignored when no alternate exists.",

        // Built-ins
        "cd" | "go" => "Changes your current working folder. Use `go ~` for home or `go ..` to go up.",
        "back" => "Jumps back to the previous folder you were in.",
        "up" => "Moves one folder up (parent directory).",
        "up2" => "Moves two folders up.",
        "up3" => "Moves three folders up.",
        "home" => "Jumps straight to your home folder (`~`).",
        "pwd" | "where" => "Prints the full path of the folder you are currently in.",
        "echo" => "Prints text or variable values (like `echo $HOME`) to the terminal.",
        "exit" => "Closes Doge Shell (optionally with an exit code like `exit 0`).",
        "export" => "Sets an environment variable visible to commands you run.",
        "alias" => "Creates or lists command shortcuts (like `alias list='ls'`).",
        "type" => "Shows whether a command is an alias, friendly command, built-in, or program on disk.",
        "history" => "Shows commands you've previously run in Doge Shell.",
        "recent" => "Shows your last 20 commands.",
        "commands" => "Lists all Doge Shell system commands, aliases, and learned auto-sudo entries.",
        "nosudo" => "Lists or removes commands that Doge Shell automatically learned need sudo.",
        "source" | "." => "Runs a script or config file inside the current shell session.",
        "reload" => "Reloads `~/.dogeshrc` so alias and prompt changes take effect immediately.",
        "explain" => "Explains what a command does in plain English.",
        "fix" => "Analyzes a failed or misspelled command, explains why it failed, and suggests a fix.",
        "/update" => "Updates Doge Shell itself to the latest published package, then reminds you to restart the shell.",
        "/setshell" => "Sets DogeSh (/usr/bin/dogesh) as your default login shell, fixes Konsole/kitty shell overrides, and configures fastfetch to display DogeSh and its version.",
        "/config" => "Views, edits, resets, or reloads Doge Shell settings stored in ~/.dogesh_config (startup banner, fastfetch, version, sudo behavior, prompt).",

        // Navigation & files
        "list" => "Lists the files and folders inside the current directory.",
        "listall" => "Lists all files (including hidden dotfiles) with permissions and sizes.",
        "details" => "Lists files with human-readable sizes (KB, MB, GB) and timestamps.",
        "folder" => "Creates a new folder (and any missing parent folders).",
        "open" => "Opens a file or folder with your default desktop app.",
        "newfile" => "Creates an empty file (or updates its timestamp if it already exists).",
        "copy" => "Copies files or folders, asking before overwriting existing files.",
        "move" => "Moves files or folders to another location (asks before overwriting).",
        "rename" => "Renames a file or folder (asks before overwriting).",
        "delete" => "Safely deletes a file or folder, asking for confirmation first (`rm -ri`). Use `forcedelete` to skip prompts.",
        "forcedelete" => "Force-deletes files and folders immediately WITHOUT asking (`rm -rf`). Use carefully!",

        // Text & searching
        "print" => "Prints the entire contents of a file to the terminal.",
        "read" => "Opens a file in a scrollable viewer (press `q` to quit).",
        "edit" => "Opens a file in your text editor.",
        "first" => "Shows the first 20 lines of a file.",
        "last" => "Shows the last 20 lines of a file.",
        "watchfile" => "Watches a file live as new lines are added (useful for logs; `Ctrl+C` to stop).",
        "findfile" => "Searches for files by name (case-insensitive) inside the current folder.",
        "findtext" => "Searches inside files for matching text.",
        "grep" => "Filters lines matching a pattern, with highlighted matches! Great with pipes: `commands | grep alias`.",
        "count" => "Counts how many lines are in a file (or piped output).",
        "compare" => "Shows the line-by-line differences between two files.",

        // Archives
        "zip" => "Creates a `.zip` archive recursively from files or folders.",
        "unzip" => "Extracts a `.zip` archive into the current folder.",
        "pack" => "Creates a compressed `.tar.gz` archive.",
        "unpack" => "Extracts a `.tar`, `.tar.gz`, or `.tar.xz` archive.",

        // System & processes
        "services" => "Lists currently running background system services.",
        "startsvc" => "Starts a background system service (uses sudo).",
        "stopsvc" => "Stops a background system service (uses sudo).",
        "svcstatus" => "Checks whether a system service is running or has errors.",
        "logs" => "Shows recent system logs to help troubleshoot errors.",
        "apps" => "Lists all running processes on the system.",
        "findapp" => "Finds running processes matching a name.",
        "killapp" => "Stops a running process by name.",
        "monitor" => "Opens a live interactive CPU/RAM/process monitor.",
        "ram" => "Shows how much RAM and swap memory is used and free.",
        "disk" => "Shows disk usage and free space for mounted drives.",
        "size" => "Shows the total size of a file or folder.",
        "uptime" => "Shows how long your computer has been turned on.",

        // Network & helpers
        "download" => "Downloads a file from a URL and saves it with its original filename.",
        "fetch" => "Fetches a URL and prints its contents directly to the terminal.",
        "myip" => "Shows your public IP address as seen from the internet.",
        "localip" => "Shows your local network interfaces and IP addresses.",
        "ports" => "Lists open network ports and which programs are listening on them.",
        "check" => "Pings a host 4 times to test your network connection.",
        "makeexec" => "Makes a script or file executable so you can run it.",
        "me" => "Prints your current username.",
        "cls" => "Clears the terminal screen.",
        "now" => "Prints the current date and time.",
        "config" => "Opens `~/.dogeshrc` in your editor so you can customize aliases and your prompt.",
        _ => return None,
    };
    Some(desc)
}
