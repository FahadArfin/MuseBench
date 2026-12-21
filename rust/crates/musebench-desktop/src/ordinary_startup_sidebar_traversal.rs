/// Return an index into the original rows so duplicate appearances always use
/// the first visible row's navigation action and revision metadata.
pub(crate) fn adjacent(
    rows: &[(&str, &str)],
    current: Option<(&str, &str)>,
    previous: bool,
) -> Option<usize> {
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<_> = (0..rows.len()).filter(|&i| seen.insert(rows[i])).collect();
    let Some(at) = unique.iter().position(|&i| Some(rows[i]) == current) else {
        return if previous {
            unique.last()
        } else {
            unique.first()
        }
        .copied();
    };
    if unique.len() == 1 {
        return None;
    }
    let next = if previous {
        at + unique.len() - 1
    } else {
        at + 1
    };
    Some(unique[next % unique.len()])
}

#[cfg(test)]
mod tests {
    use super::adjacent;

    const A: (&str, &str) = ("project", "a");
    const B: (&str, &str) = ("project", "b");
    const C: (&str, &str) = ("other", "a");

    #[test]
    fn wraps_in_display_order_across_projects_and_skips_duplicates() {
        let rows = [C, A, C, B, A];
        assert_eq!(adjacent(&rows, Some(C), false), Some(1));
        assert_eq!(adjacent(&rows, Some(A), false), Some(3));
        assert_eq!(adjacent(&rows, Some(B), false), Some(0));
        assert_eq!(adjacent(&rows, Some(C), true), Some(3));
        assert_eq!(adjacent(&rows, Some(B), true), Some(1));
    }

    #[test]
    fn project_only_and_off_page_selection_start_at_an_edge() {
        for current in [None, Some(C)] {
            assert_eq!(adjacent(&[A, B], current, false), Some(0));
            assert_eq!(adjacent(&[A, B], current, true), Some(1));
        }
    }

    #[test]
    fn never_reopens_the_only_selected_chat() {
        for reverse in [true, false] {
            assert_eq!(adjacent(&[], Some(A), reverse), None);
            assert_eq!(adjacent(&[A, A], Some(A), reverse), None);
            assert_eq!(adjacent(&[A], Some(B), reverse), Some(0));
        }
    }
}
