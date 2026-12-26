//! Shared terminal table layout; adapters format their own scalar values.

pub(super) fn render_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths = headers
        .iter()
        .map(|header| header.chars().count())
        .collect::<Vec<_>>();
    for row in rows {
        for (index, value) in row.iter().enumerate() {
            widths[index] = widths[index].max(value.chars().count());
        }
    }
    let border = |left, join, right| {
        format!(
            "{left}{}{right}\n",
            widths
                .iter()
                .map(|width| "─".repeat(width + 2))
                .collect::<Vec<_>>()
                .join(join)
        )
    };
    let line = |values: Vec<String>| format!("│ {} │\n", values.join(" │ "));
    let pad = |value: &str, width: usize| format!("{value:width$}", width = width);

    let mut output = border("┌", "┬", "┐");
    output.push_str(&line(
        headers
            .iter()
            .enumerate()
            .map(|(i, value)| pad(value, widths[i]))
            .collect(),
    ));
    output.push_str(&border("├", "┼", "┤"));
    for row in rows {
        output.push_str(&line(
            row.iter()
                .enumerate()
                .map(|(i, value)| pad(value, widths[i]))
                .collect(),
        ));
    }
    output.push_str(&border("└", "┴", "┘"));
    output
}
