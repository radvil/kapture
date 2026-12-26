use std::fs;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

fn has_command(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let p = dir.join(name);
            fs::metadata(&p).is_ok_and(|m| m.is_file())
        })
    })
}

pub fn stop_plasmashell() -> bool {
    if !has_command("systemctl") {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "stop", "plasma-plasmashell.service"])
        .status()
        .is_ok_and(|s| s.success())
}

pub fn start_plasmashell() -> bool {
    if !has_command("systemctl") {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "start", "plasma-plasmashell.service"])
        .status()
        .is_ok_and(|s| s.success())
}

fn dbus_name_available() -> bool {
    // Prefer busctl, then gdbus, then qdbus6/qdbus.
    if has_command("busctl") {
        return Command::new("busctl")
            .args(["--user", "status", "org.kde.plasmashell"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    if has_command("gdbus") {
        return Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.kde.plasmashell",
                "--object-path",
                "/PlasmaShell",
                "--method",
                "org.freedesktop.DBus.Peer.Ping",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    if has_command("qdbus6") {
        return Command::new("qdbus6")
            .args([
                "org.kde.plasmashell",
                "/PlasmaShell",
                "org.freedesktop.DBus.Peer.Ping",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    if has_command("qdbus") {
        return Command::new("qdbus")
            .args([
                "org.kde.plasmashell",
                "/PlasmaShell",
                "org.freedesktop.DBus.Peer.Ping",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    // No D-Bus probe tool available; caller should use margin-only fallback.
    false
}

pub fn wait_for_plasmashell(timeout: Duration, margin: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut available = false;
    let has_probe = has_command("busctl")
        || has_command("gdbus")
        || has_command("qdbus6")
        || has_command("qdbus");
    if has_probe {
        while Instant::now() < deadline {
            if dbus_name_available() {
                available = true;
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
    } else {
        // No probe tool: wait a conservative fixed delay.
        thread::sleep(timeout.min(Duration::from_secs(3)));
        available = true;
    }
    if available {
        thread::sleep(margin);
    }
    available
}
