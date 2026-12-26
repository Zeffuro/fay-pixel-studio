use eframe::egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, Shape};

pub(crate) fn primary_click(pos: Pos2) -> [Vec<Event>; 2] {
    [true, false].map(|pressed| {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            },
        ]
    })
}

pub(crate) fn visible(frame: &FullOutput, text: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|s| {
        if let Shape::Text(label) = &s.shape
            && label.galley.text().contains(text)
        {
            let at = label.pos + label.galley.size() * 0.5;
            return s.clip_rect.contains(at).then_some(at);
        }
        None
    })
}

pub(crate) fn registry() -> pixel_core::Registry {
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry).unwrap();
    registry
}
