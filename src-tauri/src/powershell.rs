//! Windows PowerShell as Desktop's helpers ask it (printers, scanners, certificates): without a
//! console window, which would flash on the screen at each question, and with its answer in UTF-8:
//! by itself it writes the console's old code page, in which a printer named in Chinese is lost.

use std::process::Command;

/// Before every script: what it writes is UTF-8, without a byte order mark.
const UTF8: &str = "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false; ";

/// PowerShell ready to run `script`; `apartment` for one that shows a window of a COM object (`-STA`).
pub fn command(script: &str, apartment: bool) -> Command {
    let mut command = Command::new("powershell.exe");
    command.args(arguments(script, apartment));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn arguments(script: &str, apartment: bool) -> Vec<String> {
    let mut arguments = vec!["-NoProfile".to_owned(), "-NonInteractive".to_owned()];
    if apartment {
        arguments.push("-STA".to_owned());
    }
    arguments.extend(["-Command".to_owned(), format!("{UTF8}{script}")]);
    arguments
}

/// The JSON a script answered; `null` for nothing.
pub fn answer(output: &[u8]) -> Result<serde_json::Value, String> {
    let text = String::from_utf8_lossy(output);
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    serde_json::from_str(text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_answers_in_utf8() {
        let command = command("Get-CimInstance Win32_Printer", false);
        let arguments: Vec<_> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(arguments[..2], ["-NoProfile", "-NonInteractive"]);
        assert!(arguments[3].starts_with("[Console]::OutputEncoding"));
        assert!(arguments[3].ends_with("; Get-CimInstance Win32_Printer"));
        assert!(super::arguments("scan", true).contains(&"-STA".to_owned()));
    }

    #[test]
    fn an_answer_keeps_names_in_any_script() {
        let printer = "[{\"Name\":\"\u{4e8c}\u{697c}\u{6253}\u{5370}\u{673a}\"}]";
        for output in [printer.to_owned(), format!("\u{feff}{printer}\r\n")] {
            let answer = answer(output.as_bytes()).unwrap_or_default();
            assert_eq!(
                answer[0]["Name"].as_str(),
                Some("\u{4e8c}\u{697c}\u{6253}\u{5370}\u{673a}")
            );
        }
        assert_eq!(answer(b"\r\n"), Ok(serde_json::Value::Null));
    }
}
