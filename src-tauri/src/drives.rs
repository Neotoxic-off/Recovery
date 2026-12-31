use std::io;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::system;

/// Modules load from Windows only: the folder of the user comes first otherwise,
/// and anyone could plant one there for this process to run as administrator.
const PREAMBLE: &str = r#"$env:PSModulePath = "$PSHOME\Modules"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
"#;

/// Partition sizes are preferred: Windows reports 0 for a damaged volume.
const LIST_SCRIPT: &str = r#"
$disks = @{}
Get-PhysicalDisk | ForEach-Object { $disks["$($_.DeviceId)"] = "$($_.MediaType)" }
$partitions = @{}
Get-Partition | Where-Object DriveLetter | ForEach-Object { $partitions["$($_.DriveLetter)"] = $_ }
$drives = @(Get-Volume | Where-Object { $_.DriveLetter -and "$($_.DriveType)" -ne 'CD-ROM' } |
  Sort-Object DriveLetter | ForEach-Object {
    $partition = $partitions["$($_.DriveLetter)"]
    @{
      letter = "$($_.DriveLetter)"
      label = "$($_.FileSystemLabel)"
      filesystem = "$($_.FileSystemType)"
      size = [uint64]$(if ($partition) { $partition.Size } else { $_.Size })
      free = [uint64]$_.SizeRemaining
      isSsd = $partition -and $disks["$($partition.DiskNumber)"] -eq 'SSD'
      isSystem = "$($_.DriveLetter):" -eq $env:SystemDrive
    }
  })
ConvertTo-Json -Compress -InputObject $drives
"#;

const SNAPSHOT_SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
$letters = @{}
Get-CimInstance Win32_Volume | Where-Object DriveLetter | ForEach-Object {
  $letters[$_.DeviceID] = $_.DriveLetter.Substring(0, 1)
}
$snapshots = @(Get-CimInstance Win32_ShadowCopy | Where-Object { $letters[$_.VolumeName] } |
  Sort-Object InstallDate -Descending | ForEach-Object {
    @{
      letter = $letters[$_.VolumeName]
      number = [uint32]($_.DeviceObject -replace '^.*HarddiskVolumeShadowCopy', '')
      created = [DateTimeOffset]::new($_.InstallDate).ToUnixTimeMilliseconds()
    }
  })
ConvertTo-Json -Compress -InputObject $snapshots
";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub letter: char,
    pub label: String,
    pub filesystem: String,
    pub size: u64,
    pub free: u64,
    pub is_ssd: bool,
    pub is_system: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    letter: char,
    number: u32,
    /// Milliseconds since 1970.
    created: i64,
}

pub fn list() -> io::Result<Vec<Drive>> {
    run(LIST_SCRIPT)
}

/// Windows only tells administrators.
pub fn list_snapshots() -> io::Result<Vec<Snapshot>> {
    run(SNAPSHOT_SCRIPT)
}

fn run<T: DeserializeOwned>(script: &str) -> io::Result<T> {
    let script = format!("{PREAMBLE}{script}");
    let arguments = ["-NoProfile", "-NonInteractive", "-Command", &script];
    let output = system::run(r"WindowsPowerShell\v1.0\powershell.exe", arguments)?;
    serde_json::from_slice(&output).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_includes_the_system_drive() -> io::Result<()> {
        let drives = list()?;
        assert!(drives.iter().any(|drive| drive.is_system && drive.size > 0));
        Ok(())
    }

    #[test]
    fn scripts_load_modules_from_windows_only() -> io::Result<()> {
        let folders: String = run("ConvertTo-Json $env:PSModulePath")?;
        let root = std::env::var("SystemRoot").map_err(io::Error::other)?;
        let expected = format!(r"{root}\System32\WindowsPowerShell\v1.0\Modules");
        assert!(folders.eq_ignore_ascii_case(&expected), "{folders}");
        Ok(())
    }
}
