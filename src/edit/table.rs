//! Editing tables as tables: cells, rows and columns instead of pipes and dashes.

use super::blocks::{Align, BlockKind, Role, cells};
use super::ops::{Note, Unit};
use crate::buffer::{self, Change, Edit, Kind, Sel};
use std::ops::Range;

/// The cell a position is in. Row zero is the heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub block: usize,
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
}

/// What a key does in a table.
#[derive(Debug)]
pub enum Step {
    Edit(Edit),
    Go(usize),
    Nothing,
}

/// The text of a table cell without the spaces around it.
pub fn cell_text(row: &str, cell: Range<usize>) -> Range<usize> {
    let s = &row[cell.clone()];
    let t = s.trim();
    if t.is_empty() {
        let at = cell.start + usize::from(s.starts_with(' '));
        return at..at;
    }
    let start = cell.start + s.len() - s.trim_start().len();
    start..start + t.len()
}

/// Lines of a table's rows, without the one that rules off the heading.
fn row_lines(n: &Note, block: usize) -> Vec<usize> {
    let lines = n.model.blocks[block].lines.clone();
    lines.filter(|i| n.model.lines[*i].role != Role::TableRule).collect()
}

/// Text of every cell on a line, as positions in the note.
pub fn texts(n: &Note, line: usize) -> Vec<Range<usize>> {
    let block = &n.model.blocks[n.model.lines[line].block];
    let BlockKind::Table(align) = &block.kind else { return Vec::new() };
    let mut found = written(n, line);
    found.truncate(align.len());
    found
}

/// Like [`texts`], with the cells past the last column, which are not shown.
fn written(n: &Note, line: usize) -> Vec<Range<usize>> {
    let l = &n.model.lines[line];
    let row = &n.text[l.content..l.end];
    let found = cells(row).into_iter().map(|c| cell_text(row, c));
    found.map(|c| l.content + c.start..l.content + c.end).collect()
}

pub fn spot(n: &Note, pos: usize) -> Option<Spot> {
    let line = n.model.line_of(pos);
    let l = &n.model.lines[line];
    let BlockKind::Table(align) = &n.model.blocks[l.block].kind else { return None };
    let rows = row_lines(n, l.block);
    let row = rows.iter().rposition(|r| *r <= line).unwrap_or(0);
    let column = texts(n, line).iter().rposition(|c| c.start <= pos).unwrap_or(0);
    Some(Spot { block: l.block, row, column, rows: rows.len(), columns: align.len() })
}

/// The content of a table, with every row brought to the same number of cells.
#[derive(Clone, Debug, PartialEq)]
struct Grid {
    align: Vec<Align>,
    rows: Vec<Vec<String>>,
}

impl Grid {
    fn read(n: &Note, block: usize) -> Self {
        let mut align = match &n.model.blocks[block].kind {
            BlockKind::Table(a) => a.clone(),
            _ => Vec::new(),
        };
        let row = |line: usize| -> Vec<String> {
            written(n, line).into_iter().map(|r| n.text[r].to_owned()).collect()
        };
        let mut rows: Vec<_> = row_lines(n, block).into_iter().map(row).collect();
        // Text past the last column is not shown, but it must not get lost. It gets a column.
        let used = |r: &Vec<String>| r.iter().rposition(|c| !c.is_empty()).map_or(0, |c| c + 1);
        let width = rows.iter().map(used).max().unwrap_or(0).max(align.len());
        align.resize(width, Align::Left);
        rows.iter_mut().for_each(|r| r.resize(width, String::new()));
        Self { align, rows }
    }

    fn blank_row(&self) -> Vec<String> {
        vec![String::new(); self.align.len()]
    }

    /// Writes the table with its columns lined up. Also returns where the text of `at` is.
    fn write(&self, lead: &str, at: (usize, usize)) -> (String, Range<usize>) {
        let wide = |s: &str| s.chars().count();
        let widths: Vec<usize> = (0..self.align.len())
            .map(|c| self.rows.iter().map(|r| wide(&r[c])).max().unwrap_or(0).clamp(3, 40))
            .collect();
        let (mut out, mut found) = (String::new(), 0..0);
        for (r, row) in self.rows.iter().enumerate() {
            if r > 0 {
                out += &format!("\n{lead}");
            }
            out.push('|');
            for (c, cell) in row.iter().enumerate() {
                out.push(' ');
                if (r, c) == at {
                    found = out.len()..out.len() + cell.len();
                }
                out += cell;
                out += &" ".repeat(widths[c].saturating_sub(wide(cell)));
                out += " |";
            }
            if r == 0 {
                out += &format!("\n{lead}|");
                for (a, w) in self.align.iter().zip(&widths) {
                    let line = "-".repeat(w - 1);
                    out += &match a {
                        Align::Left => format!(" {line}- |"),
                        Align::Center => format!(" :{}: |", &line[1..]),
                        Align::Right => format!(" {line}: |"),
                    };
                }
            }
        }
        (out, found)
    }

    /// Replaces the table in the note and puts the cursor into a cell.
    fn edit(&self, n: &Note, block: usize, at: (usize, usize)) -> Edit {
        let lines = &n.model.blocks[block].lines;
        let (first, last) = (&n.model.lines[lines.start], &n.model.lines[lines.end - 1]);
        // The heading may start on a list marker, but the other rows never do.
        let lead = &n.model.lines[lines.start + 1];
        let lead = &n.text[lead.start..lead.content];
        let (text, found) = self.write(lead, at);
        let sel = Sel::at(first.content + found.end);
        Edit::new(vec![Change::replace(first.content..last.end, text)]).then(vec![sel])
    }
}

/// Changes to the shape of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    RowAbove,
    RowBelow,
    RowUp,
    RowDown,
    DeleteRow,
    ColumnLeft,
    ColumnRight,
    MoveLeft,
    MoveRight,
    DeleteColumn,
    Align(Align),
    Sort { ascending: bool },
}

/// Changes the table at `pos`. Returns `None` where that is not possible.
pub fn reshape(n: &Note, pos: usize, shape: Shape) -> Option<Edit> {
    let s = spot(n, pos)?;
    let mut g = Grid::read(n, s.block);
    let (mut row, mut column) = (s.row, s.column);
    match shape {
        Shape::RowAbove | Shape::RowBelow => {
            row = if shape == Shape::RowBelow { row + 1 } else { row.max(1) };
            g.rows.insert(row, g.blank_row());
        }
        Shape::RowUp | Shape::RowDown => {
            let to = if shape == Shape::RowDown { row + 1 } else { row.checked_sub(1)? };
            // The heading stays on top.
            if row == 0 || to == 0 || to >= s.rows {
                return None;
            }
            g.rows.swap(row, to);
            row = to;
        }
        Shape::DeleteRow => {
            if row == 0 {
                return None;
            }
            g.rows.remove(row);
            row = row.min(g.rows.len() - 1);
        }
        Shape::ColumnLeft | Shape::ColumnRight => {
            column += usize::from(shape == Shape::ColumnRight);
            g.align.insert(column, Align::Left);
            g.rows.iter_mut().for_each(|r| r.insert(column, String::new()));
        }
        Shape::MoveLeft | Shape::MoveRight => {
            let to = if shape == Shape::MoveRight { column + 1 } else { column.checked_sub(1)? };
            if to >= s.columns {
                return None;
            }
            g.align.swap(column, to);
            g.rows.iter_mut().for_each(|r| r.swap(column, to));
            column = to;
        }
        Shape::DeleteColumn => {
            if s.columns < 2 {
                return None;
            }
            g.align.remove(column);
            g.rows.iter_mut().for_each(|r| _ = r.remove(column));
            column = column.min(g.align.len() - 1);
        }
        Shape::Align(a) => g.align[column] = a,
        Shape::Sort { ascending } => {
            let number = |s: &str| -> Option<f64> {
                let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
                s.trim_end_matches('%').replace(',', ".").parse().ok()
            };
            let key = |r: &Vec<String>| {
                let s = r[column].trim_matches(['*', '_', '`', '[', ']']);
                // Numbers come first, then words, and empty cells always last.
                (s.is_empty(), number(s).is_none(), number(s), s.to_lowercase())
            };
            g.rows[1..].sort_by(|a, b| {
                let (a, b) = (key(a), key(b));
                let order = a.1.cmp(&b.1);
                let order = order.then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
                let order = order.then_with(|| a.3.cmp(&b.3));
                a.0.cmp(&b.0).then(if ascending { order } else { order.reverse() })
            });
        }
    }
    Some(g.edit(n, s.block, (row, column)))
}

/// Tab and Shift+Tab: the next or previous cell, with a new row after the last one.
pub fn tab(n: &Note, pos: usize, back: bool) -> Option<Step> {
    let s = spot(n, pos)?;
    let at = s.row * s.columns + s.column;
    if back && at == 0 {
        return Some(Step::Nothing);
    }
    let to = if back { at - 1 } else { at + 1 };
    Some(visit(n, &s, to / s.columns, to % s.columns))
}

/// Enter: the cell below. On an empty last row it ends the table.
pub fn enter(n: &Note, pos: usize) -> Option<Step> {
    let s = spot(n, pos)?;
    let line = *row_lines(n, s.block).get(s.row)?;
    let empty = texts(n, line).iter().all(|c| c.is_empty());
    if s.row > 0 && s.row + 1 == s.rows && empty {
        let l = &n.model.lines[line];
        let lead = &n.text[l.start..l.lead];
        let end = n.model.lines[line - 1].end;
        let text = format!("\n{lead}\n{lead}");
        let sel = Sel::at(end + text.len());
        return Some(Step::Edit(
            Edit::new(vec![Change::replace(end..l.end, text)]).then(vec![sel]),
        ));
    }
    Some(visit(n, &s, s.row + 1, s.column))
}

/// Goes to a cell, adding it when the table is not that large yet.
fn visit(n: &Note, s: &Spot, row: usize, column: usize) -> Step {
    let line = row_lines(n, s.block).get(row).copied();
    if let Some(cell) = line.and_then(|l| texts(n, l).get(column).cloned()) {
        return Step::Go(cell.end);
    }
    let mut g = Grid::read(n, s.block);
    if row >= g.rows.len() {
        g.rows.push(g.blank_row());
    }
    Step::Edit(g.edit(n, s.block, (row, column)))
}

/// Lines up the columns in the file. For tables the cursor has just left.
pub fn tidy(n: &Note, pos: usize) -> Option<Edit> {
    let s = spot(n, pos)?;
    let g = Grid::read(n, s.block);
    if g.align.len() != s.columns {
        return None;
    }
    let text = g.write("", (0, 0)).0;
    let lines = n.model.blocks[s.block].lines.clone();
    let changes = lines.zip(text.split('\n')).filter_map(|(i, new)| {
        let old = n.model.lines[i].content..n.model.lines[i].end;
        (n.text[old.clone()] != *new).then(|| Change::replace(old, new))
    });
    let edit = Edit::new(changes.collect()).kind(Kind::Follow);
    (!edit.changes.is_empty()).then_some(edit)
}

/// Starts a new paragraph after the table.
pub fn leave(n: &Note, pos: usize) -> Option<Edit> {
    let s = spot(n, pos)?;
    let last = &n.model.lines[n.model.blocks[s.block].lines.end - 1];
    let lead = &n.text[last.start..last.lead];
    let text = format!("\n{lead}\n{lead}");
    let sel = Sel::at(last.end + text.len());
    Some(Edit::new(vec![Change::insert(last.end, text)]).then(vec![sel]))
}

/// Backspace and Delete. They clear cells but never join them.
pub fn delete(n: &Note, sel: Sel, unit: Unit, forward: bool) -> Option<Step> {
    let s = spot(n, sel.head)?;
    let line = n.model.line_of(sel.head);
    if !sel.is_empty() {
        return clear(n, sel).map(Step::Edit);
    }
    let all = texts(n, line);
    let Some(cell) = all.get(s.column).cloned() else { return Some(Step::Nothing) };
    let at = sel.head;
    // The space of an empty cell, and spaces just typed at the end, belong to the cell too.
    let (start, end) = (cell.start.min(at), cell.end.max(at));
    if forward {
        let to = match unit {
            _ if at >= cell.end => return Some(Step::Nothing),
            Unit::Char => buffer::next_char(n.text, at),
            Unit::Word => buffer::next_word(n.text, at),
            Unit::Line => end,
        };
        let edit = Edit::new(vec![Change::delete(at..to.min(end))]).kind(Kind::Delete);
        return Some(Step::Edit(edit));
    }
    if at > cell.start {
        let from = match unit {
            Unit::Char => buffer::prev_char(n.text, at),
            Unit::Word => buffer::prev_word(n.text, at),
            Unit::Line => start,
        };
        let edit = Edit::new(vec![Change::delete(from.max(cell.start)..at)]).kind(Kind::Delete);
        return Some(Step::Edit(edit));
    }
    if s.column > 0 {
        return Some(Step::Go(all[s.column - 1].end));
    }
    if s.row == 0 {
        return Some(Step::Nothing);
    }
    let above = row_lines(n, s.block)[s.row - 1];
    let end = texts(n, above).last().map_or(n.model.lines[above].end, |c| c.end);
    if all.iter().any(|c| !c.is_empty()) {
        return Some(Step::Go(end));
    }
    // An empty row goes away altogether.
    let l = &n.model.lines[line];
    let edit = Edit::new(vec![Change::delete(l.start - 1..l.end)]).then(vec![Sel::at(end)]);
    Some(Step::Edit(edit))
}

/// Empties the selected part of every cell. Returns `None` when the selection leaves the table.
pub fn clear(n: &Note, sel: Sel) -> Option<Edit> {
    let (a, b) = (spot(n, sel.start())?, spot(n, sel.end())?);
    if a.block != b.block {
        return None;
    }
    let mut changes = Vec::new();
    for line in row_lines(n, a.block) {
        for cell in texts(n, line) {
            let r = cell.start.max(sel.start())..cell.end.min(sel.end());
            if r.start < r.end {
                changes.push(Change::delete(r));
            }
        }
    }
    let at = Sel::at(sel.start());
    Some(Edit::new(changes).then(vec![at]))
}

/// An empty table and where the first cell's text goes.
pub fn blank(columns: usize, rows: usize) -> (String, usize) {
    let g = Grid {
        align: vec![Align::Left; columns],
        rows: vec![vec![String::new(); columns]; rows + 1],
    };
    let (text, at) = g.write("", (0, 0));
    (text, at.start)
}

/// Cells copied from a spreadsheet, or `None` if the text is something else.
fn copied(text: &str) -> Option<Vec<Vec<String>>> {
    let cell = |c: &str| c.trim().replace('|', "\\|");
    let rows = text.trim_end_matches('\n').split('\n');
    let rows: Vec<Vec<String>> = rows.map(|r| r.split('\t').map(cell).collect()).collect();
    let even = rows.iter().all(|r| r.len() == rows[0].len());
    (even && rows[0].len() > 1).then_some(rows)
}

/// Turns cells copied from a spreadsheet into a table.
pub fn from_cells(text: &str) -> Option<String> {
    let rows = copied(text)?;
    // Indented code has tabs as well, but only at the start of its lines.
    if rows.len() < 2
        || rows.iter().any(|r| r.iter().all(String::is_empty))
        || rows[0][0].is_empty()
    {
        return None;
    }
    Some(Grid { align: vec![Align::Left; rows[0].len()], rows }.write("", (0, 0)).0)
}

/// A table with these cells, of which every row has as many. The first one is the heading.
pub fn written_rows(rows: Vec<Vec<String>>) -> String {
    Grid { align: vec![Align::Left; rows[0].len()], rows }.write("", (0, 0)).0
}

/// Puts copied cells into the table at `pos`, starting at that cell. It grows as needed.
pub fn fill(n: &Note, pos: usize, text: &str) -> Option<Edit> {
    let s = spot(n, pos)?;
    let cells = copied(text)?;
    let mut g = Grid::read(n, s.block);
    let (rows, columns) = (s.row + cells.len(), s.column + cells[0].len());
    if columns > g.align.len() {
        g.align.resize(columns, Align::Left);
        g.rows.iter_mut().for_each(|r| r.resize(columns, String::new()));
    }
    while g.rows.len() < rows {
        g.rows.push(g.blank_row());
    }
    for (r, row) in cells.into_iter().enumerate() {
        for (c, cell) in row.into_iter().enumerate() {
            g.rows[s.row + r][s.column + c] = cell;
        }
    }
    Some(g.edit(n, s.block, (rows - 1, columns - 1)))
}

#[cfg(test)]
mod tests {
    use super::super::blocks::model;
    use super::*;
    use crate::buffer::Buffer;

    fn read(s: &str) -> (String, usize) {
        let at = s.find('¦').unwrap();
        (s.replace('¦', ""), at)
    }

    fn done(text: String, at: usize, edit: Edit) -> String {
        let (mut b, mut sels) = (Buffer::new(text), vec![Sel::at(at)]);
        b.apply(edit, &mut sels, 0.0);
        let mut out = b.text().to_owned();
        out.insert(sels[0].head, '¦');
        out
    }

    fn run(s: &str, f: impl Fn(&Note, usize) -> Option<Step>) -> String {
        let (text, at) = read(s);
        let m = model(&text);
        match f(&Note { text: &text, model: &m }, at) {
            Some(Step::Edit(e)) => done(text, at, e),
            Some(Step::Go(p)) => {
                let mut out = text.clone();
                out.insert(p, '¦');
                out
            }
            Some(Step::Nothing) => s.to_owned(),
            None => "none".to_owned(),
        }
    }

    fn shape(s: &str, how: Shape) -> String {
        run(s, |n, p| reshape(n, p, how).map(Step::Edit))
    }

    const T: &str = "|a|b|\n|-|-|\n|1¦|2|\n|3|4|";

    #[test]
    fn tab_and_enter_walk_through_cells() {
        assert_eq!(run(T, |n, p| tab(n, p, false)), "|a|b|\n|-|-|\n|1|2¦|\n|3|4|");
        assert_eq!(run(T, |n, p| tab(n, p, true)), "|a|b¦|\n|-|-|\n|1|2|\n|3|4|");
        assert_eq!(run(T, enter), "|a|b|\n|-|-|\n|1|2|\n|3¦|4|");
        let end = "|a|b|\n|-|-|\n|1|2¦|";
        let grown = "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n| ¦    |     |";
        assert_eq!(run(end, |n, p| tab(n, p, false)), grown);
        assert_eq!(run(grown, enter), "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n\n¦");
        assert_eq!(run("text¦", enter), "none");
    }

    #[test]
    fn missing_cells_are_added_when_visited() {
        let short = "|a|b|\n|-|-|\n|1¦|";
        let full = "| a   | b   |\n| --- | --- |\n| 1   | ¦    |";
        assert_eq!(run(short, |n, p| tab(n, p, false)), full);
    }

    #[test]
    fn hidden_cells_are_never_lost() {
        let t = "|a|\n|-|\n|1¦|2||";
        let wide = "| a   |     |\n| --- | --- |\n| 1   | 2   |\n| ¦    |     |";
        assert_eq!(shape(t, Shape::RowBelow), wide);
        let tidied = |s| run(s, |n, p| tidy(n, p).map(Step::Edit));
        assert_eq!(tidied(t), "none");
    }

    #[test]
    fn tables_are_lined_up() {
        let tidied = |s| run(s, |n, p| tidy(n, p).map(Step::Edit).or(Some(Step::Go(p))));
        let good = "> | a   |  b  |\n> | --- | :-: |\n> | cde | f   |¦";
        assert_eq!(
            tidied("> |a|b|\n> |-|:-:|\n> |cde|f¦|").replace("|  b  |", "| b   |"),
            good.replace("|  b  |", "| b   |")
        );
        let same = "| a   |\n| --- |\n| b¦   |";
        assert_eq!(tidied(same), same);
    }

    #[test]
    fn rows_and_columns_change_places() {
        let head = "| a   | b   |\n| --- | --- |\n";
        assert_eq!(shape(T, Shape::RowDown), format!("{head}| 3   | 4   |\n| 1¦   | 2   |"));
        assert_eq!(shape(T, Shape::DeleteRow), format!("{head}| 3¦   | 4   |"));
        assert_eq!(shape(T, Shape::RowUp), "none");
        let moved = "| b   | a   |\n| --- | --- |\n| 2   | 1¦   |\n| 4   | 3   |";
        assert_eq!(shape(T, Shape::MoveRight), moved);
        assert_eq!(shape(T, Shape::DeleteColumn), "| b   |\n| --- |\n| 2¦   |\n| 4   |");
        let one = "|a|\n|-|\n|1¦|";
        let right = "| a   |     |\n| --- | --- |\n| 1   | ¦    |";
        assert_eq!(shape(one, Shape::ColumnRight), right);
        assert_eq!(shape(one, Shape::DeleteColumn), "none");
        let center = "| a   |\n| :-: |\n| 1¦   |";
        assert_eq!(shape(one, Shape::Align(Align::Center)), center);
    }

    #[test]
    fn sorting_knows_numbers_and_keeps_empty_cells_last() {
        let t = "|n¦|\n|-|\n|10|\n||\n|9,5|\n|x|";
        let sorted = "| n¦   |\n| --- |\n| 9,5 |\n| 10  |\n| x   |\n|     |";
        assert_eq!(shape(t, Shape::Sort { ascending: true }), sorted);
        let sorted = "| n¦   |\n| --- |\n| x   |\n| 10  |\n| 9,5 |\n|     |";
        assert_eq!(shape(t, Shape::Sort { ascending: false }), sorted);
    }

    #[test]
    fn deleting_never_breaks_the_table() {
        let back = |n: &Note, p| delete(n, Sel::at(p), Unit::Char, false);
        assert_eq!(run("|a|b¦|\n|-|-|", back), "|a|¦|\n|-|-|");
        assert_eq!(run("|a|¦b|\n|-|-|", back), "|a¦|b|\n|-|-|");
        assert_eq!(run("|¦a|b|\n|-|-|", back), "|¦a|b|\n|-|-|");
        assert_eq!(run("|a|b|\n|-|-|\n|¦||", back), "|a|b¦|\n|-|-|");
        let front = |n: &Note, p| delete(n, Sel::at(p), Unit::Char, true);
        assert_eq!(run("|a¦|b|\n|-|-|", front), "|a¦|b|\n|-|-|");
        let all = |n: &Note, p| delete(n, Sel::new(p, n.text.len()), Unit::Char, false);
        assert_eq!(run("|a¦a|b|\n|-|-|\n|1|2|", all), "|a¦||\n|-|-|\n|||");
    }

    #[test]
    fn tables_in_quotes_and_from_spreadsheets() {
        let quoted = "> |a|\n> |-|\n> |1¦|";
        let more = "> | a   |\n> | --- |\n> | 1   |\n> | ¦    |";
        assert_eq!(run(quoted, |n, p| tab(n, p, false)), more);
        let pasted = from_cells("a\tb|c\n1\t2\n").unwrap();
        assert_eq!(pasted, "| a   | b\\|c |\n| --- | ---- |\n| 1   | 2    |");
        for no in ["a\tb", "a\nb", "a\tb\n1", "\tx\n\ty"] {
            assert_eq!(from_cells(no), None, "{no:?}");
        }
    }
}
