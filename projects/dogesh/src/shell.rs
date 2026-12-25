use crate::config::DogeConfig;
use crate::executor::eval_statements;
use crate::parser::parse_complete;
use crate::sudo_session::SudoSession;
use crate::sys_detect::{SystemProfile, find_executable_in_path};
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT_DOGESHRC: &str = r#"# Doge Shell configuration (~/.dogeshrc)
# Edit or remove any alias you like! Run `reload` after saving.

# --- Navigation & Folders ---
alias go='cd'
alias back='cd -'
alias up='cd ..'
alias up2='cd ../..'
alias up3='cd ../../..'
alias home='cd ~'
alias where='pwd'
alias list='ls'
alias listall='ls -la'
alias details='ls -lh'
alias folder='mkdir -p'
alias open='xdg-open'

# --- Files ---
alias newfile='touch'
alias copy='cp -ri'
alias move='mv -i'
alias rename='mv -i'
alias delete='rm -ri'
alias forcedelete='rm -rf'

# --- Reading, Editing & Searching ---
alias print='cat'
alias read='less'
alias edit='nano'
alias first='head -n 20'
alias last='tail -n 20'
alias watchfile='tail -f'
alias findfile='find . -iname'
alias findtext='grep -rnI'
alias grep='grep --color=auto'
alias count='wc -l'
alias compare='diff -u'

# --- Archives ---
alias zip='zip -r'
alias unzip='unzip'
alias pack='tar -czvf'
alias unpack='tar -xf'

# --- System & Processes ---
alias services='systemctl list-units --type=service --state=running'
alias startsvc='sudo systemctl start'
alias stopsvc='sudo systemctl stop'
alias svcstatus='systemctl status'
alias logs='journalctl -xe'
alias apps='ps aux'
alias findapp='pgrep -af'
alias killapp='pkill'
alias monitor='htop'
alias ram='free -h'
alias disk='df -h'
alias size='du -sh'
alias uptime='uptime -p'

# --- Network, Permissions & Helpers ---
alias download='curl -LO'
alias fetch='curl -sL'
alias myip='curl -s ifconfig.me'
alias localip='ip -br a'
alias ports='ss -tulnp'
alias check='ping -c 4'
alias makeexec='chmod +x'
alias me='whoami'
alias cls='clear'
alias now='date "+%Y-%m-%d %H:%M:%S"'
alias la='flatpak install'
alias recent='history 20'
alias config='nano ~/.dogeshrc'
alias reload='source ~/.dogeshrc'

# Customize your prompt using escapes: \u (user), \h (host), \w (cwd), \W (dir), \s (status arrow), \$, \?
# export DOGE_PROMPT='\e[1;36m\u@\h\e[0m \e[1;34m\w\e[0m \s '
# export DOGE_PS2='\e[90m…\e[0m '

# Sudo session settings (set to 0 to disable)
# export DOGE_SUDO_ON_START=1
# export DOGE_SUDO_KEEPALIVE=1
# export DOGE_AUTO_SUDO=1
"#;

#[derive(Debug, Clone)]
pub struct ShellState {
    pub env: HashMap<String, String>,
    pub shell_vars: HashMap<String, String>,
    pub aliases: HashMap<String, String>,
    pub sudo_cmds: BTreeSet<String>,
    pub history: Vec<String>,
    pub last_status: i32,
    pub last_cmd: String,
    pub last_stderr: String,
    pub cwd: PathBuf,
    pub should_exit: Option<i32>,
    pub interactive: bool,
    pub system: SystemProfile,
    pub config: DogeConfig,
}

impl ShellState {
    pub fn new(interactive: bool, system: SystemProfile) -> Self {
        let mut env_map: HashMap<String, String> = env::vars().collect();
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        env_map
            .entry("PWD".to_string())
            .or_insert_with(|| cwd.to_string_lossy().to_string());

        let shlvl: u32 = env_map
            .get("SHLVL")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            + 1;
        env_map.insert("SHLVL".to_string(), shlvl.to_string());

        let config = env_map
            .get("HOME")
            .map(|h| DogeConfig::load(&DogeConfig::path_in(&PathBuf::from(h))))
            .unwrap_or_default();

        env_map
            .entry("DOGE_PROMPT".to_string())
            .or_insert_with(|| config.prompt.clone());
        env_map
            .entry("DOGE_PS2".to_string())
            .or_insert_with(|| config.ps2.clone());
        env_map
            .entry("DOGE_SUDO_ON_START".to_string())
            .or_insert_with(|| bool_env(config.sudo_on_start));
        env_map
            .entry("DOGE_SUDO_KEEPALIVE".to_string())
            .or_insert_with(|| bool_env(config.sudo_keepalive));
        env_map
            .entry("DOGE_AUTO_SUDO".to_string())
            .or_insert_with(|| bool_env(config.auto_sudo));

        let path_var = env_map.get("PATH").map(String::as_str).unwrap_or("");
        let editor = env_map
            .get("EDITOR")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "nano".to_string());
        let monitor = if find_executable_in_path("htop", path_var).is_some() {
            "htop"
        } else {
            "top"
        };

        let aliases = default_aliases(&editor, monitor);

        let sudo_cmds = env_map
            .get("HOME")
            .map(|h| load_sudo_cmds(&PathBuf::from(h).join(".dogesh_sudo_cmds")))
            .unwrap_or_default();

        Self {
            env: env_map,
            shell_vars: HashMap::new(),
            aliases,
            sudo_cmds,
            history: Vec::new(),
            last_status: 0,
            last_cmd: String::new(),
            last_stderr: String::new(),
            cwd,
            should_exit: None,
            interactive,
            system,
            config,
        }
    }

    #[cfg(test)]
    pub fn new_bare() -> Self {
        Self {
            env: HashMap::new(),
            shell_vars: HashMap::new(),
            aliases: HashMap::new(),
            sudo_cmds: BTreeSet::new(),
            history: Vec::new(),
            last_status: 0,
            last_cmd: String::new(),
            last_stderr: String::new(),
            cwd: PathBuf::from("/"),
            should_exit: None,
            interactive: false,
            system: SystemProfile::default(),
            config: DogeConfig::default(),
        }
    }

    pub fn get_var(&self, name: &str) -> Option<&str> {
        self.shell_vars
            .get(name)
            .or_else(|| self.env.get(name))
            .map(|s| s.as_str())
    }

    pub fn set_var(&mut self, name: &str, value: String) {
        if self.env.contains_key(name) {
            self.env.insert(name.to_string(), value);
        } else {
            self.shell_vars.insert(name.to_string(), value);
        }
    }

    pub fn set_exported(&mut self, name: &str, value: String) {
        self.shell_vars.remove(name);
        self.env.insert(name.to_string(), value);
    }

    pub fn home_dir(&self) -> Option<PathBuf> {
        self.get_var("HOME").map(PathBuf::from)
    }

    pub fn dogeshrc_path(&self) -> Option<PathBuf> {
        self.home_dir().map(|h| h.join(".dogeshrc"))
    }

    pub fn sudo_cmds_path(&self) -> Option<PathBuf> {
        self.home_dir().map(|h| h.join(".dogesh_sudo_cmds"))
    }

    pub fn history_path(&self) -> Option<PathBuf> {
        if let Some(custom) = self.get_var("DOGE_HISTFILE") {
            return Some(PathBuf::from(custom));
        }
        self.home_dir().map(|h| h.join(".dogesh_history"))
    }

    pub fn remember_sudo_cmd(&mut self, cmd: &str) {
        if self.sudo_cmds.insert(cmd.to_string())
            && let Some(path) = self.sudo_cmds_path()
        {
            let _ = save_sudo_cmds(&path, &self.sudo_cmds);
        }
    }

    pub fn forget_sudo_cmd(&mut self, cmd: &str) -> bool {
        let removed = self.sudo_cmds.remove(cmd);
        if removed && let Some(path) = self.sudo_cmds_path() {
            let _ = save_sudo_cmds(&path, &self.sudo_cmds);
        }
        removed
    }

    pub fn record_history(&mut self, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().map(|s| s.as_str()) == Some(trimmed) {
            return;
        }
        self.history.push(trimmed.to_string());
    }

    pub fn ensure_default_rc(path: &Path) -> bool {
        if path.exists() {
            return false;
        }
        fs::write(path, DEFAULT_DOGESHRC).is_ok()
    }

    pub fn load_rc_file(&mut self, path: &Path, sudo_session: Option<&mut SudoSession>) -> i32 {
        let Ok(content) = fs::read_to_string(path) else {
            return 1;
        };
        let mut stdout = io::stdout();
        match parse_complete(&content) {
            Ok(stmts) => eval_statements(&stmts, self, &mut stdout, sudo_session),
            Err(err) => {
                eprintln!("dogesh: {}: {err}", path.display());
                err.exit_status()
            }
        }
    }
}

fn bool_env(value: bool) -> String {
    if value { "1" } else { "0" }.to_string()
}

fn default_aliases(editor: &str, monitor: &str) -> HashMap<String, String> {
    let pairs: &[(&str, &str)] = &[
        // Navigation & folders
        ("go", "cd"),
        ("back", "cd -"),
        ("up", "cd .."),
        ("up2", "cd ../.."),
        ("up3", "cd ../../.."),
        ("home", "cd ~"),
        ("where", "pwd"),
        ("list", "ls"),
        ("listall", "ls -la"),
        ("details", "ls -lh"),
        ("folder", "mkdir -p"),
        ("open", "xdg-open"),
        // Files
        ("newfile", "touch"),
        ("copy", "cp -ri"),
        ("move", "mv -i"),
        ("rename", "mv -i"),
        ("delete", "rm -ri"),
        ("forcedelete", "rm -rf"),
        // Reading, editing & searching
        ("print", "cat"),
        ("read", "less"),
        ("edit", editor),
        ("first", "head -n 20"),
        ("last", "tail -n 20"),
        ("watchfile", "tail -f"),
        ("findfile", "find . -iname"),
        ("findtext", "grep -rnI"),
        ("grep", "grep --color=auto"),
        ("count", "wc -l"),
        ("compare", "diff -u"),
        // Archives
        ("zip", "zip -r"),
        ("unzip", "unzip"),
        ("pack", "tar -czvf"),
        ("unpack", "tar -xf"),
        // System & processes
        (
            "services",
            "systemctl list-units --type=service --state=running",
        ),
        ("startsvc", "sudo systemctl start"),
        ("stopsvc", "sudo systemctl stop"),
        ("svcstatus", "systemctl status"),
        ("logs", "journalctl -xe"),
        ("apps", "ps aux"),
        ("findapp", "pgrep -af"),
        ("killapp", "pkill"),
        ("monitor", monitor),
        ("ram", "free -h"),
        ("disk", "df -h"),
        ("size", "du -sh"),
        ("uptime", "uptime -p"),
        // Network, permissions & helpers
        ("download", "curl -LO"),
        ("fetch", "curl -sL"),
        ("myip", "curl -s ifconfig.me"),
        ("localip", "ip -br a"),
        ("ports", "ss -tulnp"),
        ("check", "ping -c 4"),
        ("makeexec", "chmod +x"),
        ("me", "whoami"),
        ("cls", "clear"),
        ("now", "date \"+%Y-%m-%d %H:%M:%S\""),
        ("la", "flatpak install"),
        ("recent", "history 20"),
        ("reload", "source ~/.dogeshrc"),
    ];
    let mut map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    map.insert("config".to_string(), format!("{editor} ~/.dogeshrc"));
    map
}

fn load_sudo_cmds(path: &Path) -> BTreeSet<String> {
    let Ok(content) = fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

fn save_sudo_cmds(path: &Path, cmds: &BTreeSet<String>) -> io::Result<()> {
    let mut out =
        String::from("# Commands Doge Shell learned require sudo (remove with `nosudo <cmd>`)\n");
    for cmd in cmds {
        out.push_str(cmd);
        out.push('\n');
    }
    fs::write(path, out)
}
