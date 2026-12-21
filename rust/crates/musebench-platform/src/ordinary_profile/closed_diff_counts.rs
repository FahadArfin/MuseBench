const TRACE_LIMIT: usize = 1_000_000;
const WORK_LIMIT: usize = 8_000_000;
pub(super) const DIFF_LIMIT: usize = 2 * 1024 * 1024;

// Only offsets and UTF-16 lengths per line. Even a file made entirely of
// newlines does not allocate a String or a display record per source line.
struct Lines<'a> {
    text: &'a str,
    index: Vec<(u32, u32)>,
}
impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut index = Vec::with_capacity(text.split_inclusive('\n').count());
        let mut end = 0u32;
        for line in text.split_inclusive('\n') {
            end += line.len() as u32;
            index.push((end, line.encode_utf16().count() as u32));
        }
        Self { text, index }
    }
    fn len(&self) -> usize { self.index.len() }
    fn get(&self, i: usize) -> &'a str {
        let start = if i == 0 { 0 } else { self.index[i - 1].0 };
        &self.text[start as usize..self.index[i].0 as usize]
    }
    fn common_ends(&self, other: &Self) -> (usize, usize) {
        let (mut prefix, mut suffix) = (0, 0);
        let shared = self.len().min(other.len());
        while prefix < shared && self.get(prefix) == other.get(prefix) {
            prefix += 1;
        }
        while suffix < shared - prefix
            && self.get(self.len() - suffix - 1) == other.get(other.len() - suffix - 1)
        {
            suffix += 1;
        }
        (prefix, suffix)
    }
}

// Source capture only needs the distance. The interactive review asks for
// the same bounded traversal's trace so displayed rows and counts agree.
pub(super) fn counts(before: &str, after: &str) -> (usize, usize, bool) {
    if before.len() > DIFF_LIMIT || after.len() > DIFF_LIMIT {
        return (after.split_inclusive('\n').count(), before.split_inclusive('\n').count(), true);
    }
    let left = Lines::new(before);
    let right = Lines::new(after);
    let (prefix, suffix) = left.common_ends(&right);
    compare(&left, &right, prefix, suffix, None)
}

fn compare(
    left: &Lines<'_>, right: &Lines<'_>, prefix: usize, suffix: usize,
    mut trace: Option<&mut Vec<Vec<i32>>>,
) -> (usize, usize, bool) {
    let n = left.len() - prefix - suffix;
    let m = right.len() - prefix - suffix;
    if n == 0 || m == 0 {
        return (m, n, false);
    }
    let mut previous = vec![0i32];
    let mut cells = 1usize;
    let mut work = 0usize;
    for distance in 1..=n + m {
        cells += distance + 1;
        if cells > TRACE_LIMIT {
            return (m, n, true);
        }
        let mut current = vec![-1i32; distance + 1];
        for index in 0..=distance {
            work += 1;
            if work > WORK_LIMIT {
                return (m, n, true);
            }
            let diagonal = 2 * index as isize - distance as isize;
            let added = index == 0 || (index != distance && previous[index - 1] < previous[index]);
            let predecessor = if added {
                previous[index]
            } else {
                previous[index - 1]
            };
            if predecessor < 0 {
                continue;
            }
            let mut x = predecessor as isize + if added { 0 } else { 1 };
            let mut y = x - diagonal;
            if x > n as isize || y < 0 || y > m as isize {
                continue;
            }
            while x < n as isize && y < m as isize {
                let i = prefix + x as usize;
                let al = left.index[i].1 as usize;
                let j = prefix + y as usize;
                let bl = right.index[j].1 as usize;
                work += if al == bl { al + 1 } else { 1 };
                if work > WORK_LIMIT {
                    return (m, n, true);
                }
                if left.get(i) != right.get(j) {
                    break;
                }
                x += 1;
                y += 1;
            }
            current[index] = x as i32;
            if x == n as isize && y == m as isize {
                if let Some(trace) = trace.as_mut() { trace.push(previous); }
                return ((distance + m - n) / 2, (distance + n - m) / 2, false);
            }
        }
        if let Some(trace) = trace.as_mut() { trace.push(previous); }
        previous = current;
    }
    (m, n, true)
}

include!("closed_file_diff_page.rs");

#[cfg(test)]
mod count_bound_tests {
    use super::{counts, DIFF_LIMIT};

    #[test]
    fn oversized_diff_uses_bounded_approximation() {
        let oversized = "x".repeat(DIFF_LIMIT + 1);
        assert_eq!(counts("", &oversized), (1, 0, true));
        assert_eq!(counts(&oversized, ""), (0, 1, true));
        assert_eq!(counts("a\n", "b\n"), (1, 1, false));
    }
}
