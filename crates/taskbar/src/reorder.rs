/// The dragged slot's preview position among its peers.
pub fn preview_slot(center: f32, first_center: f32, width: f32, count: usize) -> usize {
    (((center - first_center) / width).round() as usize).min(count.saturating_sub(1))
}

pub fn move_item<T>(items: &mut [T], from: usize, to: usize) {
    if from < to {
        items[from..=to].rotate_left(1);
    } else if from > to {
        items[to..=from].rotate_right(1);
    }
}

pub fn shifted_slot(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_the_gap_at_the_next_midpoint_and_clamps_to_the_row() {
        assert_eq!(preview_slot(121.0, 100.0, 44.0, 3), 0);
        assert_eq!(preview_slot(123.0, 100.0, 44.0, 3), 1);
        assert_eq!(preview_slot(350.0, 100.0, 44.0, 3), 2);
        assert_eq!(preview_slot(0.0, 100.0, 44.0, 3), 0);
    }

    #[test]
    fn moving_one_group_preserves_the_order_of_every_other_group() {
        let mut groups = ["a", "b", "c", "d"];
        move_item(&mut groups, 0, 2);
        assert_eq!(groups, ["b", "c", "a", "d"]);
        move_item(&mut groups, 2, 0);
        assert_eq!(groups, ["a", "b", "c", "d"]);
        assert_eq!(
            (0..4).map(|i| shifted_slot(i, 0, 2)).collect::<Vec<_>>(),
            [2, 0, 1, 3]
        );
    }
}
