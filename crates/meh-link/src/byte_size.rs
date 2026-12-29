pub const MB: u64 = 1_000_000;
pub const GB: u64 = 1000 * MB;
const TB: u64 = 1000 * GB;

pub fn format_bytes(bytes: u64) -> String {
    let (unit, name) = match bytes {
        TB.. if bytes.is_multiple_of(GB) => (TB, "TB"),
        GB.. => (GB, "GB"),
        _ => (MB, "MB"),
    };
    let thousandths = bytes / (unit / 1000);
    let (whole, rest) = (thousandths / 1000, thousandths % 1000);
    let rest = format!("{rest:03}");
    match rest.trim_end_matches('0') {
        "" => format!("{whole} {name}"),
        rest => format!("{whole}.{rest} {name}"),
    }
}

fn unit(name: &str) -> Option<f64> {
    let (kibi, mb) = (1024_f64, MB as f64);
    Some(match name {
        "k" | "kb" => 1000.,
        "kib" => kibi,
        "m" | "mb" | "meg" | "megs" | "megabyte" | "megabytes" => mb,
        "mib" => kibi.powi(2),
        "g" | "gb" | "gig" | "gigs" | "gigabyte" | "gigabytes" => mb * 1e3,
        "gib" => kibi.powi(3),
        "t" | "tb" | "terabyte" | "terabytes" => mb * 1e6,
        "tib" => kibi.powi(4),
        _ => return None,
    })
}

fn number(typed: &str) -> Option<f64> {
    let typed: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    let mut groups = typed.split(['.', ',']);
    let starts_well = groups.next().is_some_and(|it| (1..=3).contains(&it.len()));
    let is_grouped = starts_well && !typed.starts_with('0') && groups.all(|it| it.len() == 3);
    let has_commas = typed.contains(',') && !typed.contains('.');
    let plain = match has_commas && is_grouped {
        true => typed.replace(',', ""),
        false => typed.replace(',', "."),
    };
    let is_plain = plain.bytes().all(|it| it.is_ascii_digit() || it == b'.');
    plain.parse().ok().filter(|_| is_plain)
}

pub fn parse_bytes(typed: &str) -> Option<u64> {
    let typed = typed.trim().to_lowercase();
    let end = typed.find(char::is_alphabetic).unwrap_or(typed.len());
    let (amount, name) = typed.split_at(end);
    let unit = match name.trim() {
        "" => MB as f64,
        name => unit(name)?,
    };
    let mb = number(amount)? * unit / MB as f64;
    Some((mb.round() as u64).saturating_mul(MB))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_read_however_people_write_it() {
        for (written, shown) in [
            ("200 mb", "200 MB"),
            ("200g", "200 GB"),
            ("  200GB ", "200 GB"),
            ("200", "200 MB"),
            ("1.5 TB", "1.5 TB"),
            ("1,5 tb", "1.5 TB"),
            ("1500 gb", "1.5 TB"),
            ("1,500 MB", "1.5 GB"),
            ("0,500 gb", "500 MB"),
            ("1 500 megabytes", "1.5 GB"),
            ("20 gigs", "20 GB"),
            (".5t", "500 GB"),
            ("1 GiB", "1.074 GB"),
            ("500000k", "500 MB"),
        ] {
            let read = parse_bytes(written).unwrap_or_else(|| panic!("{written}"));
            assert_eq!(format_bytes(read), shown, "{written}");
        }
    }

    #[test]
    fn what_isnt_a_size_isnt_guessed() {
        for written in [
            "", "gb", "lots", "-5 gb", "5 apples", "1.2.3 gb", "1e3 gb", "5 gb 3",
        ] {
            assert_eq!(parse_bytes(written), None, "{written}");
        }
        assert!(parse_bytes("99999999999999999999999 tb").is_some());
    }

    #[test]
    fn whats_shown_is_read_back_as_the_same_size() {
        for mb in [
            1,
            64,
            999,
            1000,
            1001,
            1500,
            25_000,
            1_234_567,
            2_500_000,
            100_000_000,
        ] {
            let bytes = mb * MB;
            assert_eq!(parse_bytes(&format_bytes(bytes)), Some(bytes), "{mb}");
        }
    }
}
