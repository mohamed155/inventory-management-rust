//! Windows process, registry, and elevation helpers (spec 007, T008).

use std::process::Command;

use crate::error::AppError;

const CANCELLED_EXIT_CODE: i32 = 1223;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ElevatedOutcome {
    Exited(i32),
    Cancelled,
}

/// Parses CSV rows emitted by `tasklist /FO CSV /NH`, ignoring localized status lines.
pub fn parse_tasklist_output(output: &str) -> Vec<Vec<String>> {
    output.lines().filter_map(parse_csv_row).collect()
}

fn parse_csv_row(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    let mut saw_quote = false;

    while let Some(character) = chars.next() {
        match character {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => {
                quoted = !quoted;
                saw_quote = true;
            }
            ',' if !quoted => {
                fields.push(std::mem::take(&mut field));
                saw_quote = false;
            }
            _ => field.push(character),
        }
    }

    if quoted || !saw_quote || field.trim().is_empty() && fields.is_empty() {
        return None;
    }
    fields.push(field);
    if fields.len() < 2 || fields[0].trim().is_empty() {
        None
    } else {
        Some(fields)
    }
}

/// Reads a named `REG_SZ` from `reg query` stdout, treating a missing-key error as no value.
pub fn parse_reg_query_value(output: &str, name: &str, stderr: &str) -> Option<String> {
    if stderr.contains("ERROR:") {
        return None;
    }

    output.lines().find_map(|line| {
        let line = line.trim_start();
        let value = line.strip_prefix(name)?;
        if !value.starts_with(char::is_whitespace) {
            return None;
        }
        let value = value.trim_start();
        let value = value.strip_prefix("REG_SZ")?;
        if !value.starts_with(char::is_whitespace) {
            return None;
        }
        Some(value.trim_start().to_owned())
    })
}

/// The registry views to try, in precedence order.
pub const fn registry_view_args() -> [&'static str; 2] {
    ["/reg:64", "/reg:32"]
}

/// Maps the fixed declined-UAC code to cancellation and preserves every other child code.
pub const fn map_elevated_exit_code(exit_code: i32) -> ElevatedOutcome {
    if exit_code == CANCELLED_EXIT_CODE {
        ElevatedOutcome::Cancelled
    } else {
        ElevatedOutcome::Exited(exit_code)
    }
}

/// Builds the PowerShell wrapper that starts an elevated child and waits for its exit code.
pub fn build_run_as_wrapper(encoded_script: &str) -> String {
    format!(
        "try {{ $child = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{encoded_script}') -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $child.ExitCode }} catch {{ exit {CANCELLED_EXIT_CODE} }}"
    )
}

/// Encodes a PowerShell script as UTF-16LE followed by Base64, as required by `-EncodedCommand`.
pub fn encode_powershell(script: &str) -> String {
    let bytes = script
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    encode_base64(&bytes)
}

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        encoded.push(ALPHABET[(first >> 2) as usize] as char);
        encoded.push(ALPHABET[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            encoded.push(ALPHABET[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char);
        } else {
            encoded.push('=');
        }
        if chunk.len() > 2 {
            encoded.push(ALPHABET[(third & 0b11_1111) as usize] as char);
        } else {
            encoded.push('=');
        }
    }
    encoded
}

/// Returns a command configured not to create a console window on Windows.
pub fn hidden_command(program: &str) -> Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(program);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

/// Runs a tasklist probe filtered to the current Windows user.
pub fn process_running(image_name: &str) -> Result<bool, AppError> {
    #[cfg(windows)]
    {
        let domain = std::env::var("USERDOMAIN")
            .map_err(|error| AppError::internal(format!("USERDOMAIN is unavailable: {error}")))?;
        let user = std::env::var("USERNAME")
            .map_err(|error| AppError::internal(format!("USERNAME is unavailable: {error}")))?;
        process_running_with(image_name, &domain, &user, |program, arguments| {
            let output = hidden_command(program)
                .args(arguments)
                .output()
                .map_err(|error| AppError::internal(format!("could not run tasklist: {error}")))?;
            if !output.status.success() {
                return Err(AppError::internal(format!(
                    "tasklist exited with {}",
                    output.status
                )));
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        })
    }
    #[cfg(not(windows))]
    {
        let _ = image_name;
        Err(not_supported("process_running"))
    }
}

/// Process detection with an injectable probe for deterministic tests and callers.
pub fn process_running_with<F>(
    image_name: &str,
    domain: &str,
    username: &str,
    probe: F,
) -> Result<bool, AppError>
where
    F: FnOnce(&str, &[String]) -> Result<String, AppError>,
{
    let user = format!("{domain}\\{username}");
    let arguments = vec![
        "/FI".to_owned(),
        format!("IMAGENAME eq {image_name}"),
        "/FI".to_owned(),
        format!("USERNAME eq {user}"),
        "/FO".to_owned(),
        "CSV".to_owned(),
        "/NH".to_owned(),
    ];
    let output = probe("tasklist", &arguments)?;
    Ok(!parse_tasklist_output(&output).is_empty())
}

/// Reads a registry value, trying the 64-bit view before the 32-bit view.
pub fn reg_query_value(path: &str, name: &str) -> Result<Option<String>, AppError> {
    #[cfg(windows)]
    {
        for view in registry_view_args() {
            let output = hidden_command("reg")
                .args(["query", path, "/v", name, view])
                .output()
                .map_err(|error| AppError::internal(format!("could not run reg query: {error}")))?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if let Some(value) = parse_reg_query_value(&stdout, name, &stderr) {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, name);
        Err(not_supported("reg_query_value"))
    }
}

/// Starts an elevated PowerShell process and waits for its child script to finish.
pub fn run_powershell_elevated_and_wait(script: &str) -> Result<ElevatedOutcome, AppError> {
    #[cfg(windows)]
    {
        let child_script = encode_powershell(script);
        let wrapper = build_run_as_wrapper(&child_script);
        let encoded_wrapper = encode_powershell(&wrapper);
        let status = hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &encoded_wrapper,
            ])
            .status()
            .map_err(|error| AppError::internal(format!("could not run PowerShell: {error}")))?;
        Ok(map_elevated_exit_code(status.code().unwrap_or(1)))
    }
    #[cfg(not(windows))]
    {
        let _ = script;
        Err(not_supported("run_powershell_elevated_and_wait"))
    }
}

#[cfg(not(windows))]
fn not_supported(operation: &str) -> AppError {
    AppError::internal(format!("{operation} is not supported on this platform"))
}
