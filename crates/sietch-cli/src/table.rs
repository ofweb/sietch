//! Plain-text tables with aligned columns.

pub struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new<const N: usize>(header: [&str; N]) -> Self {
        Self {
            header: header.iter().map(|h| (*h).to_owned()).collect(),
            rows: Vec::new(),
        }
    }

    pub fn row<const N: usize>(&mut self, cells: [String; N]) {
        self.rows.push(cells.to_vec());
    }

    pub fn render(&self) -> String {
        let columns = self.header.len();
        // Columns that are empty in every row are left out.
        let used: Vec<bool> = (0..columns)
            .map(|c| self.rows.iter().any(|r| !r[c].is_empty()))
            .collect();
        let widths: Vec<usize> = (0..columns)
            .map(|c| {
                self.rows
                    .iter()
                    .map(|r| r[c].chars().count())
                    .chain([self.header[c].chars().count()])
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let mut out = String::new();
        for row in std::iter::once(&self.header).chain(&self.rows) {
            let cells: Vec<String> = (0..columns)
                .filter(|&c| used[c])
                .map(|c| format!("{:<width$}", row[c], width = widths[c]))
                .collect();
            out.push_str(cells.join("  ").trim_end());
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_and_drops_empty_columns() {
        let mut t = Table::new(["#", "NAME", "EMPTY", "X"]);
        t.row(["1".into(), "documents".into(), String::new(), "a".into()]);
        t.row(["10".into(), "b".into(), String::new(), String::new()]);
        assert_eq!(t.render(), "#   NAME       X\n1   documents  a\n10  b\n");
    }
}
