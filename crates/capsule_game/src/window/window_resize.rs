/// The latest size requested by the system before the next picture.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum WindowResize {
    #[default]
    Unchanged,
    Hidden,
    Requested([u32; 2]),
}

impl WindowResize {
    /// A window with no drawable area waits for a new size.
    pub(super) fn request(&mut self, size: [u32; 2]) {
        *self = if size.contains(&0) {
            Self::Hidden
        } else {
            Self::Requested(size)
        };
    }

    /// Consumes the latest request once. Hidden windows stay hidden between pictures.
    pub(super) fn next_picture(&mut self, current: [u32; 2]) -> Self {
        match *self {
            Self::Hidden => Self::Hidden,
            Self::Requested(size) if size == current => {
                *self = Self::Unchanged;
                Self::Unchanged
            }
            _ => std::mem::take(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WindowResize;

    #[test]
    fn a_burst_of_sizes_needs_only_one_change() {
        let mut resize = WindowResize::default();
        let mut size = [960, 720];
        let mut changes = Vec::new();
        for _ in 0..72 {
            for width in [960, 732, 512, 342, 570, 944] {
                resize.request([width, 720]);
            }
            if let WindowResize::Requested(next) = resize.next_picture(size) {
                changes.push(next);
                size = next;
            }
        }
        assert_eq!(changes, [[944, 720]]);
        assert_eq!(resize.next_picture(size), WindowResize::Unchanged);
    }

    #[test]
    fn a_hidden_window_waits_until_its_size_is_restored() {
        let mut resize = WindowResize::default();
        let size = [960, 720];
        for hidden in [[0, 0], [0, 720], [960, 0]] {
            resize.request([342, 720]);
            resize.request(hidden);
            assert_eq!(resize.next_picture(size), WindowResize::Hidden);
            assert_eq!(resize.next_picture(size), WindowResize::Hidden);
            resize.request(size);
            assert_eq!(resize.next_picture(size), WindowResize::Unchanged);
        }
    }
}
