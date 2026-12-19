type Rgb = [u8; 3];

pub(crate) fn nearest(pixel: &Rgb, colors: &[Rgb]) -> u8 {
    colors
        .iter()
        .enumerate()
        .min_by_key(|(_, rgb)| {
            (0..3)
                .map(|i| u32::from(pixel[i].abs_diff(rgb[i])).pow(2))
                .sum::<u32>()
        })
        .unwrap()
        .0 as u8
}

// Median cut across a whole clip. Keep unlit LEDs exactly black.
pub(crate) fn palette(samples: &[Rgb], limit: usize) -> Vec<Rgb> {
    let mut lit: Vec<_> = samples
        .iter()
        .copied()
        .filter(|rgb| *rgb != [0; 3])
        .collect();
    let mut colors = vec![[0; 3]; usize::from(lit.len() != samples.len())];
    let mut groups = Vec::new();
    if !lit.is_empty() {
        groups.push(lit.as_mut_slice());
    }
    while groups.len() + colors.len() < limit {
        let mut best = (0, 0, 0);
        for (index, group) in groups.iter().enumerate() {
            for channel in 0..3 {
                let values = group.iter().map(|rgb| rgb[channel]);
                let range = values.clone().max().unwrap() - values.min().unwrap();
                let score = usize::from(range) * group.len();
                if score > best.0 {
                    best = (score, index, channel);
                }
            }
        }
        let (score, index, channel) = best;
        if score == 0 {
            break;
        }
        let group = groups.swap_remove(index);
        group.sort_unstable_by_key(|rgb| rgb[channel]);
        let cut = (1..group.len())
            .filter(|&i| group[i - 1][channel] != group[i][channel])
            .min_by_key(|&i| (2 * i).abs_diff(group.len()))
            .unwrap();
        let (left, right) = group.split_at_mut(cut);
        groups.extend([left, right]);
    }
    for group in groups {
        colors.push(std::array::from_fn(|i| {
            let sum: usize = group.iter().map(|rgb| usize::from(rgb[i])).sum();
            ((sum + group.len() / 2) / group.len()) as u8
        }));
    }
    colors.resize(limit, [0; 3]);
    colors
}
