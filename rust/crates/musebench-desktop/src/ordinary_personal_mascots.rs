// Match the stable mascot-0 … mascot-11 ordering from src/ui/MuseAvatar.tsx.
const PRESETS: [(&str, &str, &str); 12] = [
    ("Ocean", "#59b9fa", "#2266c4"), ("Violet", "#b29af6", "#7050b5"),
    ("Rose", "#f3a3bc", "#c25486"), ("Coral", "#f8ad88", "#d46b57"),
    ("Amber", "#f5cb79", "#c08b39"), ("Mint", "#9bd9b3", "#45977e"),
    ("Teal", "#71c9cf", "#287b91"), ("Sky", "#a7daf6", "#578fca"),
    ("Indigo", "#8f9beb", "#4b55a2"), ("Plum", "#d8a8d5", "#955f9d"),
    ("Slate", "#a6bdcb", "#557487"), ("Sand", "#e2ccaa", "#b29570"),
];

fn preset(index: u8) -> Arc<Image> {
    let (_, bright, dark) = PRESETS[index as usize];
    let eyes = match index {
        2 | 5 => "M29 41q3-5 6 0 M45 41q3-5 6 0",
        1 | 6 | 11 => "M29 40q3 4 6 0 M45 40q3 4 6 0",
        3 | 9 => "M32 39v2 M45 40q3-3 6 0",
        8 => "M32 39v2 M48 39v2 M45 33q3-2 6 0",
        _ => "M32 39v2 M48 39v2",
    };
    let mouth = match index {
        2 | 5 => "M35 48q5 8 10 0Z",
        8 => "M38 50a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
        _ => "M36 49q4 4 8 0",
    };
    let ornament = match index {
        1 | 8 => r##"<path d="m60 14 2.4 5.2 5.6.8-4 4 .9 5.6-4.9-2.7-5 2.7 1-5.6-4-4 5.6-.8Z" fill="#ffe6a1"/>"##,
        3 => r##"<path d="M60 69c10-1 13-8 10-16" stroke-width="10"/><ellipse cx="69" cy="50" rx="5" ry="7" fill="#ead1af"/>"##,
        4 => r##"<g stroke="#9b6436"><circle cx="31" cy="40" r="7"/><circle cx="49" cy="40" r="7"/><path d="M38 39q2-2 4 0"/></g>"##,
        5 => r##"<path d="M42 19C29 21 28 10 29 7c10 0 15 4 13 12Z" fill="#6a9c64"/><path d="M42 19c-1-10 7-14 15-12 0 9-5 15-15 12Z" fill="#9bc581"/>"##,
        6 => r##"<g stroke="#314c65" stroke-width="3.5"><path d="M12 43v-7a28 28 0 0 1 56 0v7"/><rect x="10" y="39" width="8" height="17" rx="4" fill="#e0f0ed"/><rect x="62" y="39" width="8" height="17" rx="4" fill="#e0f0ed"/></g>"##,
        7 => r##"<path d="M17 30c1-15 9-22 23-22s22 7 23 22" fill="#b7d6ec"/><rect x="16" y="25" width="48" height="9" rx="4" fill="#dae9ee"/><circle cx="40" cy="8" r="5" fill="#f7f4e9"/>"##,
        9 => r##"<path d="M55 21c-12-13-17-2-5 5-5 12 12 12 11-2l-6-3Z" fill="#bd75a7"/><circle cx="54" cy="24" r="3.5" fill="#ebacd0"/>"##,
        10 => r##"<g stroke="#425d70"><rect x="24" y="34" width="14" height="12" rx="4"/><rect x="42" y="34" width="14" height="12" rx="4"/><path d="M38 39q2-2 4 0"/></g>"##,
        11 => r##"<path d="m27 65-2 16 10 1 3-17" fill="#ba8161"/><path d="M22 59c12 7 24 7 36 0v8c-12 6-24 6-36 0Z" fill="#d3a17c"/>"##,
        _ => "",
    };
    // The template contains static geometry only. No names, URLs or image input enter SVG.
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 80 80" fill="none">
<defs>
 <linearGradient id="bg" x2=".8" y2="1"><stop stop-color="{bright}"/><stop offset="1" stop-color="{dark}"/></linearGradient>
 <linearGradient id="hood" x2=".4" y2="1"><stop stop-color="#fffdf7"/><stop offset="1" stop-color="#dbd5cb"/></linearGradient>
 <clipPath id="disc"><circle cx="40" cy="40" r="40"/></clipPath>
</defs>
<g clip-path="url(#disc)">
 <circle cx="40" cy="40" r="40" fill="url(#bg)"/>
 <path d="M15 71V39C15 22 24 13 40 13s25 9 25 26v32c0 13-50 13-50 0Z" fill="url(#hood)" stroke="#fffdf7" stroke-width="2.8"/>
 <ellipse cx="40" cy="42" rx="18.5" ry="21.5" fill="#f1d9b9"/>
 <ellipse cx="28" cy="47" rx="3.5" ry="2" fill="#df967e" opacity=".42"/>
 <ellipse cx="52" cy="47" rx="3.5" ry="2" fill="#df967e" opacity=".42"/>
 <path d="{eyes}" stroke="#43372f" stroke-width="2.65" stroke-linecap="round"/>
 <path d="{mouth}" stroke="#886353" stroke-width="1.7" stroke-linecap="round"/>
 <g stroke="#fff8ef" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{ornament}</g>
</g></svg>"##);
    Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
}
