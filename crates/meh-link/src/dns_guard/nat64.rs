use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const ASKED: &str = "ipv4only.arpa";
const ANSWERS: [Ipv4Addr; 2] = [Ipv4Addr::new(192, 0, 0, 170), Ipv4Addr::new(192, 0, 0, 171)];
const LENGTHS: [usize; 6] = [4, 5, 6, 7, 8, 12];
const ALWAYS_ZERO: usize = 8;

#[derive(Debug, PartialEq)]
pub struct Prefix {
    of: [u8; 16],
    length: usize,
}

pub fn prefixes(answers: &[IpAddr]) -> Vec<Prefix> {
    let mut found = vec![];
    for answer in answers {
        let IpAddr::V6(answer) = answer else { continue };
        let holds = |length: &usize| ANSWERS.contains(&inside(*answer, *length));
        found.extend(LENGTHS.into_iter().filter(holds).map(|length| Prefix {
            of: answer.octets(),
            length,
        }));
    }
    found
}

impl Prefix {
    pub fn translates(&self, address: Ipv6Addr) -> Option<Ipv4Addr> {
        let is_its = address.octets()[..self.length] == self.of[..self.length];
        is_its.then(|| inside(address, self.length))
    }
}

pub fn translated_by_any_prefix(address: Ipv6Addr) -> impl Iterator<Item = Ipv4Addr> {
    LENGTHS
        .into_iter()
        .map(move |length| inside(address, length))
}

pub fn usual() -> Prefix {
    Prefix {
        of: Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0).octets(),
        length: 12,
    }
}

fn inside(address: Ipv6Addr, length: usize) -> Ipv4Addr {
    let octets = address.octets().into_iter().enumerate().skip(length);
    let mut octets = octets.filter(|(at, _)| *at != ALWAYS_ZERO);
    let mut next = || octets.next().map_or(0, |(_, octet)| octet);
    [next(), next(), next(), next()].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_that_translates_says_what_an_address_really_is() {
        for (answer, address) in [
            ("2001:db8:c000:aa::", "2001:db8:a00:5::"),
            ("2001:db8:1c0:0:aa::", "2001:db8:10a:0:5::"),
            ("2001:db8:122:c000:0:aa00::", "2001:db8:122:a00:0:500::"),
            ("2001:db8:122:3c0:0:aa::", "2001:db8:122:30a:0:5::"),
            ("2001:db8:122:344:c0:0:aa00:0", "2001:db8:122:344:a:0:500:0"),
            (
                "2001:db8:122:344::192.0.0.171",
                "2001:db8:122:344::10.0.0.5",
            ),
        ] {
            let answers = ["192.0.0.170", answer].map(|at| at.parse().unwrap());
            let found = prefixes(&answers);
            assert_eq!(found.len(), 1, "{answer}");
            let home = found[0].translates(address.parse().unwrap());
            assert_eq!(home, Some([10, 0, 0, 5].into()), "{address}");
            let other = found[0].translates("2606:4700::1".parse().unwrap());
            assert_eq!(other, None);
        }
        let usual = ["192.0.0.170", "192.0.0.171", "2606:4700::1"];
        assert_eq!(prefixes(&usual.map(|at| at.parse().unwrap())), []);
    }
}
