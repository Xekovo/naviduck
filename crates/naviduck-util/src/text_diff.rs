//! Pure line-level LCS diff with paired modification alignment for DDL Comparison
//! (`F-XFER-003`, `80-data-transfer-sync.md` §3.1, §7.4).

/// Classification of one aligned side-by-side line pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineDiffKind {
    Same,
    Added,
    Removed,
    Changed,
}

/// One row in a side-by-side line diff view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlignedLine {
    pub left_line_no: Option<usize>,
    pub right_line_no: Option<usize>,
    pub left: String,
    pub right: String,
    pub kind: LineDiffKind,
}

/// Guard against quadratic DP memory on extraordinarily large DDL scripts.
const MAX_LCS_LINES: usize = 5_000;
const MAX_TOTAL_LINES: usize = 50_000;

#[derive(Clone, Copy)]
enum RawOp {
    Same(usize, usize),
    Remove(usize),
    Add(usize),
}

fn split_normalized_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.replace("\r\n", "\n")
        .split('\n')
        .map(ToString::to_string)
        .collect()
}

/// Computes an aligned side-by-side line diff between `left` (source) and `right` (target).
///
/// Contiguous removed + added runs are paired into [`LineDiffKind::Changed`] rows, while
/// surplus lines become [`LineDiffKind::Removed`] (left only) or [`LineDiffKind::Added`]
/// (right only).
pub fn compute_line_diff(left: &str, right: &str) -> Vec<AlignedLine> {
    let left_lines = split_normalized_lines(left);
    let right_lines = split_normalized_lines(right);
    if left_lines.is_empty() && right_lines.is_empty() {
        return Vec::new();
    }

    if left_lines.len() > MAX_TOTAL_LINES || right_lines.len() > MAX_TOTAL_LINES {
        return align_by_index(&left_lines, &right_lines);
    }

    // Trim matching prefix and suffix so typical DDL edits stay tiny inside the LCS table.
    let mut prefix = 0usize;
    while prefix < left_lines.len()
        && prefix < right_lines.len()
        && left_lines[prefix] == right_lines[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while prefix + suffix < left_lines.len()
        && prefix + suffix < right_lines.len()
        && left_lines[left_lines.len() - 1 - suffix] == right_lines[right_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_left = &left_lines[prefix..left_lines.len() - suffix];
    let mid_right = &right_lines[prefix..right_lines.len() - suffix];

    let mut ops = Vec::with_capacity(left_lines.len().max(right_lines.len()));
    for i in 0..prefix {
        ops.push(RawOp::Same(i, i));
    }

    if mid_left.len() * mid_right.len() > MAX_LCS_LINES * MAX_LCS_LINES
        || mid_left.len() > MAX_LCS_LINES
        || mid_right.len() > MAX_LCS_LINES
    {
        let common = mid_left.len().min(mid_right.len());
        for i in 0..mid_left.len() {
            if i < common && mid_left[i] == mid_right[i] {
                ops.push(RawOp::Same(prefix + i, prefix + i));
            } else {
                ops.push(RawOp::Remove(prefix + i));
                if i < mid_right.len() {
                    ops.push(RawOp::Add(prefix + i));
                }
            }
        }
        for j in mid_left.len()..mid_right.len() {
            ops.push(RawOp::Add(prefix + j));
        }
    } else {
        ops.extend(lcs_ops(mid_left, mid_right, prefix, prefix));
    }

    let tail_left_start = left_lines.len() - suffix;
    let tail_right_start = right_lines.len() - suffix;
    for i in 0..suffix {
        ops.push(RawOp::Same(tail_left_start + i, tail_right_start + i));
    }

    pair_runs(&ops, &left_lines, &right_lines)
}

fn lcs_ops(left: &[String], right: &[String], left_off: usize, right_off: usize) -> Vec<RawOp> {
    let m = left.len();
    let n = right.len();
    if m == 0 {
        return (0..n).map(|j| RawOp::Add(right_off + j)).collect();
    }
    if n == 0 {
        return (0..m).map(|i| RawOp::Remove(left_off + i)).collect();
    }

    let cols = n + 1;
    let mut dp = vec![0u32; (m + 1) * cols];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * cols + j] = if left[i] == right[j] {
                1 + dp[(i + 1) * cols + (j + 1)]
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut ops = Vec::with_capacity(m + n);
    let (mut i, mut j) = (0usize, 0usize);
    while i < m && j < n {
        if left[i] == right[j] {
            ops.push(RawOp::Same(left_off + i, right_off + j));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            ops.push(RawOp::Remove(left_off + i));
            i += 1;
        } else {
            ops.push(RawOp::Add(right_off + j));
            j += 1;
        }
    }
    while i < m {
        ops.push(RawOp::Remove(left_off + i));
        i += 1;
    }
    while j < n {
        ops.push(RawOp::Add(right_off + j));
        j += 1;
    }
    ops
}

fn pair_runs(ops: &[RawOp], left_lines: &[String], right_lines: &[String]) -> Vec<AlignedLine> {
    let mut out = Vec::with_capacity(ops.len());
    let mut idx = 0usize;
    while idx < ops.len() {
        match ops[idx] {
            RawOp::Same(li, ri) => {
                out.push(AlignedLine {
                    left_line_no: Some(li + 1),
                    right_line_no: Some(ri + 1),
                    left: left_lines[li].clone(),
                    right: right_lines[ri].clone(),
                    kind: LineDiffKind::Same,
                });
                idx += 1;
            }
            RawOp::Remove(_) | RawOp::Add(_) => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while idx < ops.len() {
                    match ops[idx] {
                        RawOp::Remove(li) => {
                            removed.push(li);
                            idx += 1;
                        }
                        RawOp::Add(ri) => {
                            added.push(ri);
                            idx += 1;
                        }
                        RawOp::Same(_, _) => break,
                    }
                }
                let paired = removed.len().min(added.len());
                for k in 0..paired {
                    let li = removed[k];
                    let ri = added[k];
                    out.push(AlignedLine {
                        left_line_no: Some(li + 1),
                        right_line_no: Some(ri + 1),
                        left: left_lines[li].clone(),
                        right: right_lines[ri].clone(),
                        kind: LineDiffKind::Changed,
                    });
                }
                for &li in &removed[paired..] {
                    out.push(AlignedLine {
                        left_line_no: Some(li + 1),
                        right_line_no: None,
                        left: left_lines[li].clone(),
                        right: String::new(),
                        kind: LineDiffKind::Removed,
                    });
                }
                for &ri in &added[paired..] {
                    out.push(AlignedLine {
                        left_line_no: None,
                        right_line_no: Some(ri + 1),
                        left: String::new(),
                        right: right_lines[ri].clone(),
                        kind: LineDiffKind::Added,
                    });
                }
            }
        }
    }
    out
}

fn align_by_index(left_lines: &[String], right_lines: &[String]) -> Vec<AlignedLine> {
    let max_len = left_lines.len().max(right_lines.len());
    let mut out = Vec::with_capacity(max_len);
    for i in 0..max_len {
        match (left_lines.get(i), right_lines.get(i)) {
            (Some(l), Some(r)) if l == r => out.push(AlignedLine {
                left_line_no: Some(i + 1),
                right_line_no: Some(i + 1),
                left: l.clone(),
                right: r.clone(),
                kind: LineDiffKind::Same,
            }),
            (Some(l), Some(r)) => out.push(AlignedLine {
                left_line_no: Some(i + 1),
                right_line_no: Some(i + 1),
                left: l.clone(),
                right: r.clone(),
                kind: LineDiffKind::Changed,
            }),
            (Some(l), None) => out.push(AlignedLine {
                left_line_no: Some(i + 1),
                right_line_no: None,
                left: l.clone(),
                right: String::new(),
                kind: LineDiffKind::Removed,
            }),
            (None, Some(r)) => out.push(AlignedLine {
                left_line_no: None,
                right_line_no: Some(i + 1),
                left: String::new(),
                right: r.clone(),
                kind: LineDiffKind::Added,
            }),
            (None, None) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_add_remove_change_duplicate_crlf_and_cjk() {
        let left = "CREATE TABLE t (\r\n  id INT,\r\n  名称 VARCHAR(50),\r\n  dup TEXT,\r\n  dup TEXT,\r\n  old_col INT,\r\n  PRIMARY KEY (id)\r\n);";
        let right = "CREATE TABLE t (\n  id BIGINT,\n  名称 VARCHAR(50),\n  dup TEXT,\n  extra_col INT,\n  dup TEXT,\n  PRIMARY KEY (id)\n);";
        let aligned = compute_line_diff(left, right);

        assert!(
            aligned.iter().any(|l| l.kind == LineDiffKind::Changed
                && l.left.contains("id INT")
                && l.right.contains("id BIGINT")),
            "{aligned:?}"
        );
        assert!(
            aligned
                .iter()
                .any(|l| l.kind == LineDiffKind::Same && l.left.contains("名称 VARCHAR(50)")),
            "{aligned:?}"
        );
        assert!(
            aligned
                .iter()
                .any(|l| l.kind == LineDiffKind::Added && l.right.contains("extra_col")),
            "{aligned:?}"
        );
        assert!(
            aligned
                .iter()
                .any(|l| l.kind == LineDiffKind::Removed && l.left.contains("old_col")),
            "{aligned:?}"
        );
    }

    #[test]
    fn empty_sides_produce_expected_add_remove() {
        let added = compute_line_diff("", "a\nb");
        assert_eq!(added.len(), 2);
        assert!(added.iter().all(|l| l.kind == LineDiffKind::Added));

        let removed = compute_line_diff("a\nb", "");
        assert_eq!(removed.len(), 2);
        assert!(removed.iter().all(|l| l.kind == LineDiffKind::Removed));

        assert!(compute_line_diff("", "").is_empty());
    }
}
