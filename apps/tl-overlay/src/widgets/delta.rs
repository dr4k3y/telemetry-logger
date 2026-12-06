//! The time delta widget. What it draws (`frame`, `display_list_into`) is
//! `tl_widgets::delta`; this module only turns the tracker's view into the
//! values it takes.

use tl_live::DeltaView;
use tl_widgets::delta::DeltaValues;

/// What the delta tracker knows, as the values of the widget.
pub fn values(view: &DeltaView) -> DeltaValues {
    DeltaValues {
        delta: view.delta,
        predicted: view.predicted,
        reference: view.reference.map(|(t, src)| (t, src.label())),
        final_delta: view.final_delta,
        new_best: view.new_best,
    }
}

#[cfg(test)]
mod tests {
    use tl_live::RefSource;

    use super::*;

    #[test]
    fn the_view_gives_the_same_values() {
        let view = DeltaView {
            delta: Some(-0.42),
            predicted: Some(199.99),
            reference: Some((200.41, RefSource::Session)),
            final_delta: Some(-0.5),
            new_best: true,
        };
        let v = values(&view);
        assert_eq!(v.delta, Some(-0.42));
        assert_eq!(v.predicted, Some(199.99));
        assert_eq!(v.reference, Some((200.41, "session")));
        assert_eq!(v.final_delta, Some(-0.5));
        assert!(v.new_best);
        // What the Overlays tab previews is what the overlay shows while
        // placing it.
        let sample = DeltaView {
            delta: Some(-0.42),
            predicted: Some(199.99),
            reference: Some((200.41, RefSource::Session)),
            final_delta: None,
            new_best: false,
        };
        assert_eq!(values(&sample), DeltaValues::SAMPLE);
    }
}
