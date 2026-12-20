//! Colors and themes.

pub type Rgb = (u8, u8, u8);

pub fn hex(h: &str) -> Rgb {
    let h = h.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    (p(0), p(2), p(4))
}

pub fn make_gradient(stops: &[&str]) -> Vec<Rgb> {
    let rgb: Vec<Rgb> = stops.iter().map(|s| hex(s)).collect();
    let n = 101;
    (0..n)
        .map(|i| {
            let t = i as f64 / (n - 1) as f64 * (rgb.len() - 1) as f64;
            let k = (t as usize).min(rgb.len() - 2);
            let f = t - k as f64;
            let (a, b) = (rgb[k], rgb[k + 1]);
            let mix = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * f).round_ties_even() as u8;
            (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
        })
        .collect()
}

/// Gradient color at t in [0, 1].
pub fn gat(grad: &[Rgb], t: f64) -> Rgb {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    grad[(t * (grad.len() - 1) as f64) as usize]
}

pub struct Theme {
    pub bg: Rgb,
    pub main_fg: Rgb,
    pub title: Rgb,
    pub hi_fg: Rgb,
    pub dim: Rgb,
    pub inactive: Rgb,
    pub meter_bg: Rgb,
    pub div: Rgb,
    pub sel_bg: Rgb,
    pub sel_fg: Rgb,
    pub cpu_box: Rgb,
    pub mem_box: Rgb,
    pub net_box: Rgb,
    pub proc_box: Rgb,
    pub gpu_box: Rgb,
    pub g_cpu: Vec<Rgb>,
    pub g_used: Vec<Rgb>,
    pub g_avail: Vec<Rgb>,
    pub g_swap: Vec<Rgb>,
    pub g_disk: Vec<Rgb>,
    pub g_down: Vec<Rgb>,
    pub g_up: Vec<Rgb>,
    pub g_proc: Vec<Rgb>,
}

pub const THEME_NAMES: &[&str] = &["Default", "Nord", "Gruvbox", "Dracula", "Monochrome"];

type G = [&'static str; 3];

struct Def {
    flat: [&'static str; 15],
    grads: [G; 8],
}

const DEFS: [Def; 5] = [
    Def {
        flat: ["#0d0e11", "#cccccc", "#ffffff", "#e05a5a", "#7a7a7a", "#40403e", "#3a3a38", "#30302e",
               "#6a2f2f", "#ffffff", "#3d7b46", "#8a882e", "#423ba5", "#923535", "#7a4a9c"],
        grads: [["#77ca9b", "#cbc06c", "#dc4c4c"], ["#592b26", "#d65a4a", "#ff4769"],
                ["#4e3f0e", "#c9a73f", "#ffe6a2"], ["#163350", "#3a8fc0", "#74e6fc"],
                ["#384f21", "#7fb04e", "#b5e685"], ["#291f75", "#4f43a3", "#b0a9de"],
                ["#620665", "#7d4180", "#dcafde"], ["#80d0a3", "#dcd179", "#d45454"]],
    },
    Def {
        flat: ["#2e3440", "#d8dee9", "#eceff4", "#88c0d0", "#616e88", "#434c5e", "#3b4252", "#3b4252",
               "#4c566a", "#eceff4", "#5e81ac", "#5e81ac", "#5e81ac", "#5e81ac", "#5e81ac"],
        grads: [["#a3be8c", "#ebcb8b", "#bf616a"], ["#4c566a", "#81a1c1", "#bf616a"],
                ["#4c566a", "#8fbcbb", "#a3be8c"], ["#4c566a", "#81a1c1", "#88c0d0"],
                ["#4c566a", "#a3be8c", "#a3be8c"], ["#3b4252", "#5e81ac", "#88c0d0"],
                ["#3b4252", "#b48ead", "#d8b7d1"], ["#a3be8c", "#ebcb8b", "#bf616a"]],
    },
    Def {
        flat: ["#282828", "#ebdbb2", "#fbf1c7", "#fe8019", "#928374", "#504945", "#3c3836", "#3c3836",
               "#665c54", "#fbf1c7", "#98971a", "#d79921", "#458588", "#cc241d", "#b16286"],
        grads: [["#b8bb26", "#fabd2f", "#fb4934"], ["#504945", "#d65d0e", "#fb4934"],
                ["#504945", "#d79921", "#fabd2f"], ["#504945", "#458588", "#83a598"],
                ["#504945", "#98971a", "#b8bb26"], ["#3c3836", "#458588", "#83a598"],
                ["#3c3836", "#b16286", "#d3869b"], ["#b8bb26", "#fabd2f", "#fb4934"]],
    },
    Def {
        flat: ["#282a36", "#f8f8f2", "#ffffff", "#ff79c6", "#6272a4", "#44475a", "#44475a", "#44475a",
               "#6272a4", "#ffffff", "#50fa7b", "#f1fa8c", "#8be9fd", "#ff79c6", "#bd93f9"],
        grads: [["#50fa7b", "#f1fa8c", "#ff5555"], ["#44475a", "#ffb86c", "#ff5555"],
                ["#44475a", "#f1fa8c", "#f1fa8c"], ["#44475a", "#8be9fd", "#8be9fd"],
                ["#44475a", "#50fa7b", "#50fa7b"], ["#44475a", "#bd93f9", "#d6bcfa"],
                ["#44475a", "#ff79c6", "#ffb3e0"], ["#50fa7b", "#f1fa8c", "#ff5555"]],
    },
    Def {
        flat: ["#0c0c0c", "#c8c8c8", "#ffffff", "#ffffff", "#7a7a7a", "#3a3a3a", "#2e2e2e", "#3a3a3a",
               "#505050", "#ffffff", "#8a8a8a", "#8a8a8a", "#8a8a8a", "#8a8a8a", "#8a8a8a"],
        grads: [["#606060", "#a0a0a0", "#ffffff"], ["#404040", "#909090", "#ffffff"],
                ["#404040", "#909090", "#ffffff"], ["#404040", "#909090", "#ffffff"],
                ["#404040", "#909090", "#ffffff"], ["#404040", "#909090", "#ffffff"],
                ["#404040", "#909090", "#ffffff"], ["#808080", "#c0c0c0", "#ffffff"]],
    },
];

impl Theme {
    pub fn named(name: &str) -> Theme {
        let i = THEME_NAMES.iter().position(|n| *n == name).unwrap_or(0);
        let d = &DEFS[i];
        let f = |k: usize| hex(d.flat[k]);
        let g = |k: usize| make_gradient(&d.grads[k]);
        Theme {
            bg: f(0), main_fg: f(1), title: f(2), hi_fg: f(3), dim: f(4), inactive: f(5), meter_bg: f(6),
            div: f(7), sel_bg: f(8), sel_fg: f(9), cpu_box: f(10), mem_box: f(11), net_box: f(12),
            proc_box: f(13), gpu_box: f(14),
            g_cpu: g(0), g_used: g(1), g_avail: g(2), g_swap: g(3), g_disk: g(4), g_down: g(5),
            g_up: g(6), g_proc: g(7),
        }
    }
}
