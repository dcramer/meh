const GENERIC: [&str; 2] = ["iPhone", "iPad"];

pub fn name_to_pair_with(given: String, model: &str) -> String {
    if !GENERIC.contains(&given.as_str()) {
        return given;
    }
    sold_as(model).map_or(given, str::to_owned)
}

fn sold_as(model: &str) -> Option<&'static str> {
    Some(match model {
        "iPhone12,1" => "iPhone 11",
        "iPhone12,3" => "iPhone 11 Pro",
        "iPhone12,5" => "iPhone 11 Pro Max",
        "iPhone12,8" | "iPhone14,6" => "iPhone SE",
        "iPhone13,1" => "iPhone 12 mini",
        "iPhone13,2" => "iPhone 12",
        "iPhone13,3" => "iPhone 12 Pro",
        "iPhone13,4" => "iPhone 12 Pro Max",
        "iPhone14,2" => "iPhone 13 Pro",
        "iPhone14,3" => "iPhone 13 Pro Max",
        "iPhone14,4" => "iPhone 13 mini",
        "iPhone14,5" => "iPhone 13",
        "iPhone14,7" => "iPhone 14",
        "iPhone14,8" => "iPhone 14 Plus",
        "iPhone15,2" => "iPhone 14 Pro",
        "iPhone15,3" => "iPhone 14 Pro Max",
        "iPhone15,4" => "iPhone 15",
        "iPhone15,5" => "iPhone 15 Plus",
        "iPhone16,1" => "iPhone 15 Pro",
        "iPhone16,2" => "iPhone 15 Pro Max",
        "iPhone17,1" => "iPhone 16 Pro",
        "iPhone17,2" => "iPhone 16 Pro Max",
        "iPhone17,3" => "iPhone 16",
        "iPhone17,4" => "iPhone 16 Plus",
        "iPhone17,5" => "iPhone 16e",
        "iPhone18,1" => "iPhone 17 Pro",
        "iPhone18,2" => "iPhone 17 Pro Max",
        "iPhone18,3" => "iPhone 17",
        "iPhone18,4" => "iPhone Air",
        "iPhone18,5" => "iPhone 17e",
        "iPhone19,2" => "iPhone 18 Pro",
        "iPhone19,3" | "iPhone19,7" => "iPhone 18 Pro Max",
        "iPhone19,4" => "iPhone Duo",
        "iPad11,1" | "iPad11,2" | "iPad14,1" | "iPad14,2" | "iPad16,1" | "iPad16,2"
        | "iPad19,1" | "iPad19,2" => "iPad mini",
        "iPad11,3" | "iPad11,4" | "iPad13,1" | "iPad13,2" | "iPad13,16" | "iPad13,17"
        | "iPad14,8" | "iPad14,9" | "iPad14,10" | "iPad14,11" | "iPad15,3" | "iPad15,4"
        | "iPad15,5" | "iPad15,6" | "iPad16,8" | "iPad16,9" | "iPad16,10" | "iPad16,11" => {
            "iPad Air"
        }
        "iPad8,1" | "iPad8,2" | "iPad8,3" | "iPad8,4" | "iPad8,5" | "iPad8,6" | "iPad8,7"
        | "iPad8,8" | "iPad8,9" | "iPad8,10" | "iPad8,11" | "iPad8,12" | "iPad13,4"
        | "iPad13,5" | "iPad13,6" | "iPad13,7" | "iPad13,8" | "iPad13,9" | "iPad13,10"
        | "iPad13,11" | "iPad14,3" | "iPad14,4" | "iPad14,5" | "iPad14,6" | "iPad16,3"
        | "iPad16,4" | "iPad16,5" | "iPad16,6" | "iPad17,1" | "iPad17,2" | "iPad17,3"
        | "iPad17,4" => "iPad Pro",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(given: &str, model: &str) -> String {
        name_to_pair_with(given.to_owned(), model)
    }

    #[test]
    fn a_name_that_every_phone_has_becomes_its_model() {
        assert_eq!(named("iPhone", "iPhone19,2"), "iPhone 18 Pro");
        assert_eq!(named("iPad", "iPad16,1"), "iPad mini");
    }

    #[test]
    fn a_name_of_its_own_stays() {
        assert_eq!(named("Work phone", "iPhone19,2"), "Work phone");
        assert_eq!(named("studio", "arm64"), "studio");
    }

    #[test]
    fn a_model_newer_than_this_app_keeps_the_name_it_gave() {
        assert_eq!(named("iPhone", "iPhone99,1"), "iPhone");
        assert_eq!(named("iPad", ""), "iPad");
    }
}
