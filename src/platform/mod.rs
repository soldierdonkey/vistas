//! The only platform-specific code ([app-shell](../../docs/features/app-shell.md)).
//! Both modules expose the same items.

/// The seed in a URL query such as `?seed=42`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn parse_seed(query: &str) -> Option<u32> {
    query
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("seed="))?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn seed_query() {
        assert_eq!(super::parse_seed("?seed=42"), Some(42));
        assert_eq!(super::parse_seed("?a=1&seed=7"), Some(7));
        assert_eq!(super::parse_seed("?seed=x"), None);
        assert_eq!(super::parse_seed(""), None);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

/// Desktop only: `--headless` renders offscreen to a PNG.
#[cfg(not(target_arch = "wasm32"))]
pub mod headless;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::*;
