//! A folder this process may read but not write, as in a host sandbox (OV170-396).

#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

/// Refuses every write below the folder until it is dropped.
pub struct Denied(PathBuf);

impl Denied {
    /// `None` when this account writes there anyway, as root does.
    pub fn new(folder: &Path) -> Option<Self> {
        let denied = Self(folder.to_owned());
        set(folder, true);
        let probe = folder.join("write-probe");
        if std::fs::write(&probe, b"x").is_ok() {
            let _ = std::fs::remove_file(probe);
            return None;
        }
        Some(denied)
    }
}

impl Drop for Denied {
    fn drop(&mut self) {
        set(&self.0, false);
    }
}

#[cfg(windows)]
fn set(folder: &Path, deny: bool) {
    // Everyone: create files and folders, write attributes, delete.
    let rule: &[&str] = if deny {
        &["/deny", "*S-1-1-0:(OI)(CI)(WD,AD,WEA,WA,DE,DC)"]
    } else {
        &["/remove:d", "*S-1-1-0"]
    };
    let status = std::process::Command::new("icacls")
        .arg(folder)
        .args(rule)
        .args(["/T", "/C", "/Q"])
        .stdout(std::process::Stdio::null())
        .status()
        .expect("icacls runs");
    assert!(status.success(), "icacls {rule:?}");
}

#[cfg(unix)]
fn set(folder: &Path, deny: bool) {
    use std::os::unix::fs::PermissionsExt;
    let change = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    // A folder must be writable again before its content can be changed back.
    if !deny {
        change(folder, 0o755);
    }
    for entry in std::fs::read_dir(folder).expect("folder").flatten() {
        let kind = entry.file_type().expect("file type");
        if kind.is_dir() {
            set(&entry.path(), deny);
        } else if kind.is_file() {
            change(&entry.path(), if deny { 0o444 } else { 0o644 });
        }
    }
    if deny {
        change(folder, 0o555);
    }
}

/// A folder this process may list but not open the usual way, as a Windows sandbox grants the
/// user folder (OV170-449). Its permissions, extended attributes and traversal are refused; what
/// lies below is untouched.
#[cfg(windows)]
#[allow(dead_code)] // other targets include this file without using it
pub struct ListOnly(PathBuf);

#[cfg(windows)]
#[allow(dead_code)]
impl ListOnly {
    pub fn new(folder: &Path) -> Self {
        let user = std::process::Command::new("whoami")
            .output()
            .expect("whoami runs");
        let user = String::from_utf8_lossy(&user.stdout).trim().to_owned();
        // S-1-3-4 is "owner rights": without it the owner keeps reading the permissions.
        let status = std::process::Command::new("icacls")
            .arg(folder)
            .args(["/deny", "*S-1-3-4:(RC,REA,X)"])
            .arg(format!("{user}:(RC,REA,X)"))
            .stdout(std::process::Stdio::null())
            .status()
            .expect("icacls runs");
        let restricted = Self(folder.to_owned());
        assert!(status.success(), "icacls /deny");
        // The rights `std` and `cap-std` ask for to read a folder.
        assert!(
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x0200_0000)
                .open(folder)
                .is_err(),
            "the folder still opens the usual way"
        );
        restricted
    }
}

/// `icacls` must read the permissions it changes, which is what is refused here, so the list is
/// written without being read.
#[cfg(windows)]
impl Drop for ListOnly {
    fn drop(&mut self) {
        const SCRIPT: &str = r#"
Add-Type -Namespace Hive -Name Acl -MemberDefinition '[System.Runtime.InteropServices.DllImport("advapi32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] public static extern bool SetFileSecurityW(string name, uint info, byte[] descriptor);'
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$list = New-Object Security.AccessControl.RawSecurityDescriptor("D:(A;OICI;FA;;;$sid)(A;OICI;FA;;;SY)")
$bytes = New-Object byte[] $list.BinaryLength
$list.GetBinaryForm($bytes, 0)
if (-not [Hive.Acl]::SetFileSecurityW($env:HIVE_TEST_FOLDER, 4, $bytes)) { exit 1 }
"#;
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .env("HIVE_TEST_FOLDER", &self.0)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("could not restore the permissions of {}", self.0.display());
        }
    }
}
