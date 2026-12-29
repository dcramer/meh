const VOWELS: &[u8] = b"aeiouAEIOU";
const NEAR: [&[u8]; 11] = [
    b"sz", b"td", b"kg", b"pb", b"fv", b"mn", b"CXJ", b"tC", b"sX", b"fT", b"tT",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound(Vec<u8>);

impl Sound {
    pub fn of(letters: &str) -> Self {
        let all = letters.as_bytes();
        let (mut said, mut at) = (vec![], 0);
        while at < all.len() {
            let (sounds, taken) = next(all, at, said.last().copied());
            for sound in sounds.bytes() {
                if said.last() != Some(&sound) {
                    said.push(sound);
                }
            }
            at += taken;
        }
        Self(said)
    }

    pub fn is_like(&self, other: &Self, percent: usize) -> Option<usize> {
        let (first, others) = (self.0.first()?, other.0.first()?);
        if instead(*first, *others) > 50 {
            return None;
        }
        let longest = self.0.len().max(other.0.len());
        if self.0.len().abs_diff(other.0.len()) > 3 {
            return None;
        }
        let apart = self.apart(other);
        (apart <= percent * longest).then(|| apart * 100 / longest)
    }

    fn apart(&self, other: &Self) -> usize {
        let mut before = vec![0];
        for sound in &other.0 {
            before.push(before[before.len() - 1] + left_out(*sound));
        }
        for mine in &self.0 {
            let mut now = vec![before[0] + left_out(*mine)];
            for (at, theirs) in other.0.iter().enumerate() {
                let swapped = before[at] + instead(*mine, *theirs);
                let less = before[at + 1] + left_out(*mine);
                let more = now[at] + left_out(*theirs);
                now.push(swapped.min(less).min(more));
            }
            before = now;
        }
        before[other.0.len()]
    }
}

fn is_vowel(sound: u8) -> bool {
    VOWELS.contains(&sound)
}

fn left_out(sound: u8) -> usize {
    match sound {
        it if is_vowel(it) => 40,
        b'r' | b'h' => 60,
        _ => 100,
    }
}

fn instead(one: u8, other: u8) -> usize {
    if one == other {
        return 0;
    }
    match (is_vowel(one), is_vowel(other)) {
        (true, true) => {
            let are_short = one.is_ascii_lowercase() && other.is_ascii_lowercase();
            if are_short || one.eq_ignore_ascii_case(&other) {
                30
            } else {
                50
            }
        }
        (false, false) => {
            let is_near = |its: &&[u8]| its.contains(&one) && its.contains(&other);
            if NEAR.iter().any(is_near) { 50 } else { 100 }
        }
        _ => 120,
    }
}

fn next(all: &[u8], at: usize, before: Option<u8>) -> (&'static str, usize) {
    let rest = &all[at..];
    let is = |ahead: usize, any: &[u8]| rest.get(ahead).is_some_and(|it| any.contains(it));
    let vowel = |ahead| is(ahead, b"aeiouy");
    let consonant = |ahead: usize| rest.get(ahead).is_some_and(|it| !b"aeiou".contains(it));
    let is_long = consonant(1) && is(2, b"e") && matches!(&rest[3..], b"" | b"s" | b"d");
    let is_second = at == 1 && !is_vowel(all[0]);
    match rest {
        [b'k' | b'g', b'n', ..] if at == 0 => ("n", 2),
        [b'w', b'r', ..] if at == 0 => ("r", 2),
        [b'p', b's', ..] if at == 0 => ("s", 2),
        [b'g', b'h', ..] if at == 0 => ("g", 2),
        [b'x', ..] if at == 0 => ("z", 1),
        [b'y', ..] if at == 0 && vowel(1) => ("j", 1),
        b"y" | b"i" | b"ie" | b"ee" | b"ey" | b"ea" | b"eigh" if at > 0 => ("E", rest.len()),
        [b's', b'c', b'h', ..] if vowel(3) => ("sk", 3),
        [b's', b'c', b'h', ..] => ("X", 3),
        [b't', b'c', b'h', ..] => ("C", 3),
        [b'c', b'h', b'r' | b'l', ..] => ("k", 2),
        [b'c', b'h', ..] => ("C", 2),
        [b's', b'h', ..] => ("X", 2),
        [b'p', b'h', ..] => ("f", 2),
        [b't', b'h', ..] => ("T", 2),
        [b't', b'i', b'a', ..] | [b't', b'i', b'o', b'n', ..] | [b'c', b'i', b'a' | b'o', ..] => {
            ("X", 2)
        }
        [b's', b's', b'i', b'o', b'n', ..] => ("X", 3),
        [b'd', b'g', b'e' | b'i' | b'y', ..] => ("J", 2),
        [b'e', b'i', b'g', b'h', ..] => ("A", 4),
        [b'i', b'g', b'h', ..] => ("I", 3),
        [b'a' | b'o', b'u', b'g', b'h', ..] => ("O", 4),
        [b'g', b'h', ..] => ("", 2),
        [b'c', b'k', ..] => ("k", 2),
        [b'c', b'e' | b'i' | b'y', ..] => ("s", 1),
        [b'c', ..] => ("k", 1),
        [b'q', b'u', ..] => ("kw", 2),
        [b'q', ..] => ("k", 1),
        [b'x', ..] => ("ks", 1),
        [b'j', ..] | [b'g', b'e' | b'i', ..] => ("J", 1),
        [b'u', b'y', b'e', ..] => ("I", 3),
        [b'u', b'y', ..] => ("I", 2),
        [b'i', b'e', ..] if is_second => ("I", 2),
        [b'y', ..] if is_second && consonant(1) => ("I", 1),
        [b'e', b'e' | b'a', ..] | [b'i', b'e', ..] => ("E", 2),
        [b'a' | b'e', b'i' | b'y', ..] => ("A", 2),
        [b'o', b'o' | b'u', ..] | [b'e', b'w', ..] | [b'u', b'e', ..] => ("U", 2),
        [b'a', b'u' | b'w', ..] | [b'o', b'a' | b'w', ..] => ("O", 2),
        [b'o', b'r', ..] => ("O", 1),
        [b'e', b'r', after, ..] if *after != b'r' && !vowel(2) => ("a", 2),
        [b'a', ..] if is_long => ("A", 1),
        [b'i', ..] if is_long => ("I", 1),
        [b'o', ..] if is_long => ("O", 1),
        b"e" if before.is_some_and(|it| !is_vowel(it)) => ("", 1),
        [b'h', ..] if before.is_some_and(is_vowel) && !vowel(1) => ("", 1),
        [b'y', ..] => ("i", 1),
        [b'w', ..] if !vowel(1) => ("", 1),
        [letter, ..] => (one(*letter), 1),
        [] => ("", 1),
    }
}

fn one(letter: u8) -> &'static str {
    const LETTERS: &str = "abcdefghijklmnopqrstuvwxyz";
    let at = usize::from(letter.wrapping_sub(b'a'));
    LETTERS.get(at..=at).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_like(one: &str, other: &str) -> bool {
        Sound::of(one).is_like(&Sound::of(other), 6).is_some()
    }

    #[test]
    fn what_sounds_the_same_is_told_from_what_doesnt() {
        for (one, other) in [
            ("cramer", "kramer"),
            ("sentry", "centry"),
            ("sentry", "century"),
            ("vercel", "versal"),
            ("supabase", "superbase"),
            ("tauri", "tori"),
            ("kaylee", "kayleigh"),
            ("schuyler", "schiler"),
            ("github", "gethub"),
            ("jon", "john"),
            ("pydantic", "piedantic"),
        ] {
            assert!(is_like(one, other), "{one} and {other}");
        }
        for (one, other) in [
            ("cramer", "grammar"),
            ("cramer", "cranmer"),
            ("sentry", "center"),
            ("sentry", "sundry"),
            ("kaylee", "kelly"),
            ("kaylee", "haley"),
            ("bram", "graham"),
            ("bram", "brian"),
            ("zod", "sod"),
            ("", "a"),
        ] {
            assert!(!is_like(one, other), "{one} and {other}");
        }
    }
}
