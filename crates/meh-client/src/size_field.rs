use meh_link::size;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Automatic,
    NoLimit,
    Bytes(u64),
}

impl Size {
    pub fn words(self) -> String {
        match self {
            Self::Automatic => "Automatic".to_owned(),
            Self::NoLimit => "No limit".to_owned(),
            Self::Bytes(bytes) => size::words(bytes),
        }
    }

    fn is_meant_by(self, typed: &str) -> bool {
        match self {
            Self::Automatic => matches!(typed, "automatic" | "auto"),
            Self::NoLimit => {
                matches!(
                    typed,
                    "no limit" | "unlimited" | "none" | "never" | "off" | "no"
                )
            }
            Self::Bytes(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeField {
    pub usual: Size,
    pub also: &'static [Size],
    pub example: u64,
}

impl SizeField {
    pub fn read(self, typed: &str) -> Result<Size, String> {
        let typed = typed.trim().to_lowercase();
        if typed.is_empty() {
            return Ok(self.usual);
        }
        let word = self.also.iter().find(|it| it.is_meant_by(&typed));
        let size = word
            .copied()
            .or_else(|| size::typed(&typed).map(Size::Bytes));
        size.ok_or_else(|| self.how())
    }

    fn how(self) -> String {
        let example = size::words(self.example);
        let also: Vec<_> = self.also.iter().map(|it| it.words()).collect();
        let such = match &*also {
            [] => example,
            [one] => format!("{example}, or {one}"),
            [firsts @ .., last] => format!("{example}, {} or {last}", firsts.join(", ")),
        };
        format!("That isn't a size. Type one such as {such}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::size::{GB, MB};

    const ANY: SizeField = SizeField {
        usual: Size::Automatic,
        also: &[Size::Automatic, Size::NoLimit],
        example: 200 * GB,
    };
    const ONLY_A_SIZE: SizeField = SizeField {
        usual: Size::Bytes(200 * MB),
        also: &[],
        example: 500 * MB,
    };

    #[test]
    fn what_you_type_is_shown_the_same_way_whatever_you_typed() {
        for (field, typed, shown) in [
            (ANY, "200g", "200 GB"),
            (ANY, "200", "200 MB"),
            (ANY, "2000", "2 GB"),
            (ANY, " AUTO ", "Automatic"),
            (ANY, "", "Automatic"),
            (ANY, "Unlimited", "No limit"),
            (ONLY_A_SIZE, "1500 mb", "1.5 GB"),
            (ONLY_A_SIZE, "", "200 MB"),
        ] {
            let size = field.read(typed).unwrap();
            assert_eq!(size.words(), shown, "{typed}");
            assert_eq!(field.read(shown), Ok(size), "{shown}");
        }
    }

    #[test]
    fn what_isnt_one_says_what_would_be() {
        let why = |field: SizeField, typed| field.read(typed).unwrap_err();
        assert_eq!(
            why(ANY, "lots"),
            "That isn't a size. Type one such as 200 GB, Automatic or No limit."
        );
        assert_eq!(
            why(ONLY_A_SIZE, "no limit"),
            "That isn't a size. Type one such as 500 MB."
        );
    }
}
