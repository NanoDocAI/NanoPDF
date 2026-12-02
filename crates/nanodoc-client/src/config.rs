//! Gateway addresses shared by desktop login and headless parsing defaults.
//! Internal builds can supply both gateways when compiling the client.

const GATEWAYS: (&str, &str) = match (option_env!("NANODOC_BUILD_DOMESTIC_URL"), option_env!("NANODOC_BUILD_INTERNATIONAL_URL")) {
    (Some(domestic), Some(international)) => {
        assert!(!domestic.is_empty() && !international.is_empty(), "NanoDoc build gateway URLs must be non-empty");
        (domestic, international)
    }
    (domestic, international) => {
        assert!(domestic.is_none() && international.is_none(), "set both NANODOC_BUILD_DOMESTIC_URL and NANODOC_BUILD_INTERNATIONAL_URL");
        ("https://nanodoc.paodingai.com/nanodoc/", "https://nanodoc.ai/nanodoc")
    }
};

pub const DOMESTIC_BASE_URL: &str = GATEWAYS.0;
pub const INTERNATIONAL_BASE_URL: &str = GATEWAYS.1;
