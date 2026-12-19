use pixel_outputs::{Panel, Wall};

fn panel(id: &str, slot: u8, width: u32, height: u32, rotation: u16) -> Panel {
    Panel {
        rotation,
        brightness: 100,
        ..Panel::new(id, slot, width, height)
    }
}

#[test]
fn quarter_turns_map_every_rectangular_pixel_to_wire_order() {
    for (angle, expected) in [
        (0, [0, 1, 2, 3, 4, 5]),
        (90, [1, 3, 5, 0, 2, 4]),
        (180, [5, 4, 3, 2, 1, 0]),
        (270, [4, 2, 0, 5, 3, 1]),
    ] {
        let wall = Wall::new(vec![panel("A", 3, 3, 2, angle)]).unwrap();
        assert_eq!(wall.size(), if angle % 180 == 0 { (3, 2) } else { (2, 3) });
        let frames = wall.split(&[0, 1, 2, 3, 4, 5].map(|v| [v; 3])).unwrap();
        assert_eq!((frames[0].width, frames[0].height), (3, 2));
        assert_eq!(frames[0].pixels, expected.map(|v| [v; 3]));
    }
}

#[test]
fn mixed_wall_routes_only_covered_pixels_and_dims_each_panel_once() {
    let wall = Wall::new(vec![
        Panel {
            brightness: 50,
            ..panel("D", 3, 2, 2, 270)
        },
        panel("B", 1, 4, 1, 90),
        Panel {
            brightness: 0,
            ..panel("C", 2, 2, 1, 0)
        },
        panel("A", 0, 3, 2, 0),
    ])
    .unwrap();
    assert_eq!(wall.size(), (5, 6));
    assert_eq!(wall.bounds("B"), Some((3, 0, 1, 4)));
    assert_eq!(wall.bounds("C"), Some((0, 4, 2, 1)));
    assert_eq!(wall.bounds("D"), Some((3, 4, 2, 2)));
    assert_eq!(wall.bounds("missing"), None);
    let stage: Vec<_> = (0..30).map(|v| [v, 255, 0]).collect();
    let frames = wall.split(&stage).unwrap();
    let ids: Vec<_> = frames.iter().map(|f| f.panel_id.as_str()).collect();
    assert_eq!(ids, ["A", "B", "C", "D"]);
    assert_eq!(frames[0].pixels, [0, 1, 2, 5, 6, 7].map(|v| [v, 255, 0]));
    assert_eq!(frames[1].pixels, [3, 8, 13, 18].map(|v| [v, 255, 0]));
    assert_eq!(frames[2].pixels, [[0; 3]; 2]);
    assert_eq!(frames[3].pixels, [14, 11, 14, 12].map(|v| [v, 127, 0]));
    assert!(wall.split(&stage[..29]).is_err());
    assert!(wall.split(&[[0; 3]; 31]).is_err());
}

#[test]
fn moving_swaps_occupied_slots_and_reflows_empty_rows() {
    let wall = Wall::new(vec![panel("A", 0, 64, 16, 90), panel("B", 1, 32, 32, 0)]).unwrap();
    assert_eq!(wall.size(), (48, 64));
    let swap = wall.moved("A", 1).unwrap();
    assert_eq!(swap.bounds("A"), Some((32, 0, 16, 64)));
    assert_eq!(swap.bounds("B"), Some((0, 0, 32, 32)));
    assert_eq!(swap.moved("A", 2).unwrap().size(), (32, 96));
    assert_eq!(wall.bounds("A"), Some((0, 0, 16, 64)));
    assert!(wall.moved("A", 4).is_err());
    assert!(wall.moved("missing", 2).is_err());
}

#[test]
fn malformed_layouts_and_overflow_are_rejected_before_render() {
    let a = Panel {
        address: "ABC".into(),
        ..Panel::new("A", 0, 2, 2)
    };
    for bad in [
        Panel {
            address: "abc".into(),
            ..Panel::new("B", 1, 2, 2)
        },
        Panel {
            brightness: 101,
            ..Panel::new("B", 1, 2, 2)
        },
        panel("B", 1, 2, 2, 45),
        Panel::new("B", 0, 2, 2),
        Panel::new("A", 1, 2, 2),
        Panel::new(" ", 1, 2, 2),
        Panel::new("B", 255, 2, 2),
        Panel::new("B", 1, 0, 2),
        Panel::new("B", 1, u32::MAX, 1),
        Panel::new("B", 2, 1, u32::MAX),
        Panel::new("B", 1, u32::MAX, u32::MAX),
    ] {
        assert!(Wall::new(vec![a.clone(), bad]).is_err());
    }
    assert!(Wall::new(vec![]).is_err());
}
