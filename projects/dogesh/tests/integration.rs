use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

static COUNTER: AtomicUsize = AtomicUsize::new(0);
// Writing fake executables and spawning commands must not overlap across test
// threads: a forked child can inherit the write fd for a script and make the
// next `exec` fail intermittently with ETXTBSY.
static RUN_LOCK: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    RUN_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_dogesh")
}

fn full_version() -> String {
    match option_env!("DOGE_PKGREL") {
        Some(pkgrel) if !pkgrel.is_empty() => format!("{}-{pkgrel}", env!("CARGO_PKG_VERSION")),
        _ => env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn make_temp_dir(prefix: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("dogesh_it_{prefix}_{}_{}", std::process::id(), id));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_exec(dir: &Path, name: &str, body: &str) {
    let _guard = serial();
    let p = dir.join(name);
    // Atomic replace avoids ETXTBSY when tests run in parallel and another
    // thread forks while a script is still open for writing.
    let tmp = dir.join(format!(".{name}.tmp.{}", std::process::id()));
    fs::write(&tmp, body).unwrap();
    let mut perms = fs::metadata(&tmp).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&tmp, perms).unwrap();
    fs::rename(&tmp, &p).unwrap();
}

fn run_c(cmd: &str, home: &Path, extra_path: Option<&Path>) -> Output {
    let _guard = serial();
    let mut c = Command::new(bin_path());
    c.args(["-c", cmd])
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"));
    if let Some(p) = extra_path {
        let cur = std::env::var("PATH").unwrap_or_default();
        c.env("PATH", format!("{}:{cur}", p.display()));
    }
    c.output().unwrap()
}

#[test]
fn builtins_and_default_aliases_work() {
    let home = make_temp_dir("builtins");
    let sample = home.join("hello.txt");
    fs::write(&sample, "much wow").unwrap();

    let out = run_c(
        &format!(
            "go {}; where; print hello.txt; export FOO=bar; echo $FOO; type go; type delete; type forcedelete; type zip; type la",
            home.display()
        ),
        &home,
        None,
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains(&home.display().to_string()));
    assert!(stdout.contains("much wow"));
    assert!(stdout.contains("bar"));
    assert!(stdout.contains("go is aliased to `cd'"));
    assert!(stdout.contains("delete is aliased to `rm -ri'"));
    assert!(stdout.contains("forcedelete is aliased to `rm -rf'"));
    assert!(stdout.contains("zip is aliased to `zip -r'"));
    assert!(stdout.contains("la is aliased to `flatpak install'"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn el_prefix_switches_pacman_and_yay_on_arch() {
    let home = make_temp_dir("arch");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "pacman", "#!/bin/sh\necho \"PACMAN:$*\"\n");
    write_exec(&fake_bin, "yay", "#!/bin/sh\necho \"YAY:$*\"\n");

    let profile = "\
distro_name=Arch Linux
distro_id=arch
pkg_manager=pacman
alt_pkg_manager=yay
cmd.install=sudo pacman -S
cmd.remove=sudo pacman -R
cmd.restart=sudo systemctl reboot
cmd.shutdown=sudo systemctl poweroff
alt.install=yay -S
alt.remove=yay -R
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    let out = run_c(
        "install python; el install python; remove python; el remove python; restart; shutdown",
        &home,
        Some(&fake_bin),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec![
            "SUDO:pacman -S python",
            "YAY:-S python",
            "SUDO:pacman -R python",
            "YAY:-R python",
            "SUDO:systemctl reboot",
            "SUDO:systemctl poweroff",
        ]
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn el_prefix_ignored_when_no_alternate_exists() {
    let home = make_temp_dir("debian");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "apt", "#!/bin/sh\necho \"APT:$*\"\n");

    let profile = "\
distro_name=Ubuntu 24.04
distro_id=ubuntu
pkg_manager=apt
cmd.install=sudo apt install
cmd.remove=sudo apt remove
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    let out = run_c(
        "install python; el install python; el remove python",
        &home,
        Some(&fake_bin),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec![
            "SUDO:apt install python",
            "SUDO:apt install python",
            "SUDO:apt remove python",
        ]
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn forcedelete_and_auto_sudo_list_and_commands_builtin() {
    let home = make_temp_dir("helpers");
    let target = home.join("scratch_dir");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("a.txt"), "bye").unwrap();

    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "mytool", "#!/bin/sh\necho \"USER:$*\"\n");
    fs::write(home.join(".dogesh_sudo_cmds"), "mytool\n").unwrap();

    let out = run_c(
        &format!(
            "forcedelete {}; mytool hi; nosudo; nosudo mytool; mytool bye; commands",
            target.display()
        ),
        &home,
        Some(&fake_bin),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!target.exists());
    assert!(stdout.contains("SUDO:mytool hi"));
    assert!(stdout.contains("Removed `mytool` from auto-sudo list."));
    assert!(stdout.contains("USER:bye"));
    assert!(stdout.contains("=== Aliases ==="));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn scripting_if_for_while_and_command_subst() {
    let home = make_temp_dir("script");
    let script = r#"
x=hello
echo "$(echo $x) world"
if test 1 -eq 2; then
    echo bad
elif test "$x" = "hello"; then
    echo ok
else
    echo nope
fi
for item in a b c; do
    echo -n "$item-"
done
echo done
"#;
    let out = run_c(script, &home, None);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout, "hello world\nok\na-b-c-done\n");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn source_builtin_loads_file() {
    let home = make_temp_dir("source");
    let rc = home.join("extra.sh");
    fs::write(&rc, "export GREET=howdy\nalias wave='echo hi'\n").unwrap();

    let out = run_c(
        &format!("source {}; echo $GREET; wave", rc.display()),
        &home,
        None,
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout, "howdy\nhi\n");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn reports_standard_exit_codes() {
    let home = make_temp_dir("codes");

    let missing = run_c("definitely_not_a_real_command_xyz", &home, None);
    assert_eq!(missing.status.code(), Some(127));

    let syntax = run_c("if true; then echo hi", &home, None);
    assert_eq!(syntax.status.code(), Some(2));

    let exit_custom = run_c("exit 7", &home, None);
    assert_eq!(exit_custom.status.code(), Some(7));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn pipes_and_grep_alias_work() {
    let home = make_temp_dir("pipes");
    let out = run_c("commands | grep zip", &home, None);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("zip"));
    assert!(stdout.contains("unzip"));

    let out2 = run_c("echo much wow | grep wow", &home, None);
    assert!(out2.status.success());
    assert!(String::from_utf8_lossy(&out2.stdout).contains("much wow"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn explain_and_fix_builtins_work() {
    let home = make_temp_dir("explain_fix");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(
        &fake_bin,
        "pacman",
        "#!/bin/sh\nif [ \"$1\" = \"-Ssq\" ]; then printf 'python\\nperl\\npatch\\n'; fi\n",
    );

    let profile = "\
distro_name=Arch Linux
distro_id=arch
pkg_manager=pacman
alt_pkg_manager=yay
cmd.install=sudo pacman -S
cmd.remove=sudo pacman -R
alt.install=yay -S
alt.remove=yay -R
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    let out = run_c(
        "explain install; fix install pthon; fix delete locked_dir; fix lits",
        &home,
        Some(&fake_bin),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("Installs a software package"));
    assert!(stdout.contains("install python"));
    assert!(stdout.contains("forcedelete locked_dir"));
    assert!(stdout.contains("list"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn el_prefix_is_ignored_for_commands_without_alternates() {
    let home = make_temp_dir("el_ignored");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "pacman", "#!/bin/sh\necho \"PACMAN:$*\"\n");
    write_exec(&fake_bin, "yay", "#!/bin/sh\necho \"YAY:$*\"\n");
    write_exec(&fake_bin, "sayhi", "#!/bin/sh\necho SAYHI\n");
    fs::write(home.join("sample.txt"), "wow\n").unwrap();

    let profile = "\
distro_name=Arch Linux
distro_id=arch
pkg_manager=pacman
alt_pkg_manager=yay
cmd.install=sudo pacman -S
cmd.remove=sudo pacman -R
cmd.restart=sudo systemctl reboot
alt.install=yay -S
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    let out = run_c(
        &format!(
            "el go {}; el print sample.txt; el where; el echo hello; el sayhi; \
             el remove python; el restart; el el install python",
            home.display()
        ),
        &home,
        Some(&fake_bin),
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec![
            "wow",
            &home.display().to_string(),
            "hello",
            "SAYHI",
            "SUDO:pacman -R python",
            "SUDO:systemctl reboot",
            "YAY:-S python",
        ]
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn fix_uses_last_failed_command_unless_overridden() {
    let home = make_temp_dir("fix_auto");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(
        &fake_bin,
        "pacman",
        "#!/bin/sh\nif [ \"$1\" = \"-Ssq\" ]; then printf 'python\\nperl\\npatch\\n'; fi\n",
    );

    let profile = "\
distro_name=Arch Linux
distro_id=arch
pkg_manager=pacman
alt_pkg_manager=yay
cmd.install=sudo pacman -S
cmd.remove=sudo pacman -R
alt.install=yay -S
alt.remove=yay -R
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    // Bare `fix` analyzes the previous failed command.
    let out = run_c("lits; fix", &home, Some(&fake_bin));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(stdout.contains("`lits` isn't a recognized command."));
    assert!(
        stdout
            .lines()
            .any(|l| l.contains("Try:") && l.contains("list")),
        "stdout: {stdout}"
    );

    // `el` is ignored before `fix`, and `fix` still must not overwrite the
    // previous failure with itself.
    let out_el = run_c("lits; el fix", &home, Some(&fake_bin));
    let stdout_el = String::from_utf8_lossy(&out_el.stdout);
    assert!(out_el.status.success());
    assert!(stdout_el.contains("`lits` isn't a recognized command."));
    assert!(
        stdout_el
            .lines()
            .any(|l| l.contains("Try:") && l.contains("list")),
        "stdout: {stdout_el}"
    );

    // An explicit different command overrides the last failed command.
    let out_override = run_c("lits; fix install pthon", &home, Some(&fake_bin));
    let stdout_override = String::from_utf8_lossy(&out_override.stdout);
    assert!(out_override.status.success());
    assert!(stdout_override.contains("Package `pthon`"));
    assert!(stdout_override.contains("install python"));
    assert!(!stdout_override.contains("lits"));

    // Failures inside a pipeline are remembered too.
    let out_pipe = run_c("echo hi | lits; fix", &home, Some(&fake_bin));
    let stdout_pipe = String::from_utf8_lossy(&out_pipe.stdout);
    assert!(out_pipe.status.success());
    assert!(stdout_pipe.contains("`lits` isn't a recognized command."));
    assert!(
        stdout_pipe
            .lines()
            .any(|l| l.contains("Try:") && l.contains("list")),
        "stdout: {stdout_pipe}"
    );

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn slash_update_runs_package_manager_update_for_dogesh() {
    let home = make_temp_dir("self_update");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "pacman", "#!/bin/sh\necho \"PACMAN:$*\"\n");

    let profile = "\
distro_name=Arch Linux
distro_id=arch
pkg_manager=pacman
cmd.install=sudo pacman -S
cmd.remove=sudo pacman -R
";
    fs::write(home.join(".dogesh_system"), profile).unwrap();

    let out = run_c("/update; explain /update", &home, Some(&fake_bin));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("SUDO:pacman -Sy --needed dogesh"), "stdout: {stdout}");
    assert!(stdout.contains("Updates Doge Shell itself"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn config_builtin_views_and_edits_settings() {
    let home = make_temp_dir("config_cmd");

    let out = run_c(
        "/config set fastfetch_on_start false; /config get fastfetch_on_start; \
         /config set prompt 'doge> '; /config get prompt; /config reset fastfetch_on_start; \
         /config get fastfetch_on_start; /config",
        &home,
        None,
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("fastfetch_on_start=false"), "stdout: {stdout}");
    assert!(stdout.contains("prompt=doge> \n"), "stdout: {stdout}");
    assert!(stdout.contains("fastfetch_on_start=true"), "stdout: {stdout}");
    assert!(stdout.contains("Doge Shell settings"));

    let settings = fs::read_to_string(home.join(".dogesh_config")).unwrap();
    assert!(settings.contains("fastfetch_on_start=true"));
    assert!(settings.contains("prompt=doge> "));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn setshell_changes_login_shell_and_updates_fastfetch_config() {
    let home = make_temp_dir("setshell");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");

    let ff_dir = home.join(".config/fastfetch");
    fs::create_dir_all(&ff_dir).unwrap();
    let ff_config = ff_dir.join("config.jsonc");
    fs::write(
        &ff_config,
        "{\n  // keep this comment\n  \"modules\": [\"os\", \"shell\", \"memory\"]\n}\n",
    )
    .unwrap();

    let kitty_dir = home.join(".config/kitty");
    fs::create_dir_all(&kitty_dir).unwrap();
    let kitty_conf = kitty_dir.join("kitty.conf");
    fs::write(&kitty_conf, "shell fish\ninclude rice-shell.conf\n").unwrap();
    fs::write(kitty_dir.join("rice-shell.conf"), "# DarkShadow's Shell\nshell /usr/bin/fish\n")
        .unwrap();

    let konsole_dir = home.join(".local/share/konsole");
    fs::create_dir_all(&konsole_dir).unwrap();
    let profile = konsole_dir.join("Default.profile");
    fs::write(
        &profile,
        "[General]\nName=Default\nCommand=/usr/bin/fish\n",
    )
    .unwrap();

    let out = run_c("/setshell; explain /setshell", &home, Some(&fake_bin));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("SUDO:sh -c"), "stdout: {stdout}");
    assert!(stdout.contains("/etc/shells"), "stdout: {stdout}");
    assert!(stdout.contains("SUDO:chsh -s"), "stdout: {stdout}");
    assert!(stdout.contains("Default shell set to DogeSh"), "stdout: {stdout}");
    assert!(stdout.contains("kitty config updated"), "stdout: {stdout}");
    assert!(stdout.contains("konsole config updated"), "stdout: {stdout}");
    assert!(
        stdout.contains(&format!("DogeSh {}", full_version())),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("Sets DogeSh (/usr/bin/dogesh) as your default login shell"));

    let patched = fs::read_to_string(&ff_config).unwrap();
    assert!(patched.contains("// keep this comment"), "patched: {patched}");
    assert!(
        patched.contains(&format!("\"format\": \"DogeSh {}\"", full_version())),
        "patched: {patched}"
    );
    assert!(!patched.contains("\"os\", \"shell\""), "patched: {patched}");

    let kitty = fs::read_to_string(&kitty_conf).unwrap();
    let last_shell = kitty
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("shell "))
        .unwrap()
        .trim();
    assert!(last_shell.ends_with("/dogesh"), "kitty: {kitty}");
    let shell_lines = kitty
        .lines()
        .filter(|line| line.trim_start().starts_with("shell "))
        .count();
    assert_eq!(shell_lines, 2, "kitty: {kitty}");

    let konsole = fs::read_to_string(&profile).unwrap();
    assert!(konsole.contains("Command="), "konsole: {konsole}");
    assert!(!konsole.contains("fish"), "konsole: {konsole}");
    assert!(konsole.contains("/dogesh"), "konsole: {konsole}");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn setshell_creates_terminal_overrides_when_configs_are_missing() {
    let home = make_temp_dir("setshell_missing");
    let fake_bin = home.join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    write_exec(&fake_bin, "sudo", "#!/bin/sh\necho \"SUDO:$*\"\n");
    write_exec(&fake_bin, "kitty", "#!/bin/sh\n");

    let out = run_c("/setshell", &home, Some(&fake_bin));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let kitty_conf = home.join(".config/kitty/kitty.conf");
    assert!(kitty_conf.is_file(), "stdout: {stdout}");
    let kitty = fs::read_to_string(&kitty_conf).unwrap();
    assert!(kitty.contains("shell "), "kitty: {kitty}");
    assert!(kitty.contains("dogesh"), "kitty: {kitty}");

    let konsole_profile = home.join(".local/share/konsole/Shell.profile");
    assert!(konsole_profile.is_file(), "stdout: {stdout}");
    let konsole = fs::read_to_string(&konsole_profile).unwrap();
    assert!(konsole.contains("Command="), "konsole: {konsole}");
    assert!(konsole.contains("dogesh"), "konsole: {konsole}");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn version_flag_prints_dogesh_version() {
    let out = Command::new(bin_path()).arg("--version").output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(
        stdout.starts_with(&format!("DogeSh {}", full_version())),
        "stdout: {stdout}"
    );
}
