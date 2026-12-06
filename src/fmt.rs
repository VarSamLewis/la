//! Formatting checks for La source files.
//!
//! La is stricter than SQL about formatting to keep code readable and
//! consistent. These checks run in `la parse` (backend-independent).

/// Check formatting/style rules for a La source file.
///
/// Returns `Ok(())` if formatting is acceptable, otherwise an error describing
/// the first violation found.
pub fn check_format(source: &str) -> Result<(), String> {
    for (idx, line) in source.lines().enumerate() {
        let line_no = idx + 1;

        // Disallow tab characters - La uses spaces for indentation.
        if line.contains('\t') {
            return Err(format!(
                "line {line_no}: tabs are not allowed; use 4 spaces for indentation"
            ));
        }

        // Disallow trailing whitespace (except empty line is fine).
        if line.ends_with(' ') || line.ends_with('\t') {
            return Err(format!(
                "line {line_no}: trailing whitespace is not allowed"
            ));
        }

        // Enforce 4-space indentation increments for leading spaces.
        let leading_spaces = line.chars().take_while(|c| *c == ' ').count();
        if !line.trim().is_empty() && leading_spaces % 4 != 0 {
            return Err(format!(
                "line {line_no}: indentation must be a multiple of 4 spaces (found {leading_spaces})"
            ));
        }
    }

    // Require file to end with a newline for clean diffs/tooling.
    if !source.is_empty() && !source.ends_with('\n') {
        return Err("file must end with a newline".to_string());
    }

    Ok(())
}
