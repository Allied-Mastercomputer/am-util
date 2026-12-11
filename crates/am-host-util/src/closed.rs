//! [`closed_set!`](crate::closed_set): an enum for a closed set of stored names, each variant written as its exact
//! stored spelling.

/// A name that is not one of the spellings of its closed set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{input}` is not a valid {what}")]
pub struct ParseNameError {
    /// What was parsed (`status`, `role`, …).
    pub what: &'static str,
    /// The text that was parsed.
    pub input: String,
}

/// An enum whose variants are a closed set of stored names: `Variant = "spelling"`, and after `as` what the set is
/// called in a parse error.
///
/// The enum derives `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `Hash`, `PartialOrd` and `Ord` (declaration
/// order), and gets `ALL` and `NAMES` (values and spellings in declaration order), `as_str`, `parse`, `FromStr`
/// (with [`ParseNameError`]), `Display`, and serde as the spelling.
///
/// ```
/// am_host_util::closed_set! {
///     /// How far a line is.
///     pub enum Reach as "reach" { Near = "near", Slow = "slow" }
/// }
/// assert_eq!(Reach::Slow.as_str(), "slow");
/// assert_eq!(Reach::parse("near"), Some(Reach::Near));
/// assert_eq!(Reach::NAMES, ["near", "slow"]);
/// assert_eq!("far".parse::<Reach>().unwrap_err().to_string(), "`far` is not a valid reach");
/// ```
#[macro_export]
macro_rules! closed_set {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident as $what:literal { $($(#[$vmeta:meta])* $variant:ident = $text:literal),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        $vis enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: [Self; [$($text),+].len()] = [$(Self::$variant),+];
            /// Every stored spelling, in declaration order.
            pub const NAMES: [&'static str; [$($text),+].len()] = [$($text),+];

            /// The stored spelling.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            /// The value of a stored spelling.
            #[must_use]
            pub fn parse(text: &str) -> ::core::option::Option<Self> {
                match text {
                    $($text => ::core::option::Option::Some(Self::$variant),)+
                    _ => ::core::option::Option::None,
                }
            }
        }

        impl ::core::str::FromStr for $name {
            type Err = $crate::ParseNameError;

            fn from_str(text: &str) -> ::core::result::Result<Self, Self::Err> {
                Self::parse(text).ok_or_else(|| $crate::ParseNameError { what: $what, input: text.to_owned() })
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl $crate::__serde::Serialize for $name {
            fn serialize<S: $crate::__serde::Serializer>(&self, serializer: S) -> ::core::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> $crate::__serde::Deserialize<'de> for $name {
            fn deserialize<D: $crate::__serde::Deserializer<'de>>(
                deserializer: D,
            ) -> ::core::result::Result<Self, D::Error> {
                let text = <::std::string::String as $crate::__serde::Deserialize>::deserialize(deserializer)?;
                Self::parse(&text)
                    .ok_or_else(|| <D::Error as $crate::__serde::de::Error>::unknown_variant(&text, &Self::NAMES))
            }
        }
    };
}

#[cfg(test)]
mod tests {
    crate::closed_set! {
        /// A test set.
        enum Shade as "shade" { Light = "light", Dark = "dark-ish" }
    }

    #[test]
    fn spellings_round_trip_through_every_form() {
        assert_eq!(Shade::ALL, [Shade::Light, Shade::Dark]);
        for shade in Shade::ALL {
            assert_eq!(shade.as_str().parse::<Shade>(), Ok(shade));
            assert_eq!(shade.to_string(), shade.as_str());
            let json = serde_json::to_string(&shade).unwrap();
            assert_eq!(serde_json::from_str::<Shade>(&json).unwrap(), shade);
        }
        assert_eq!(serde_json::to_string(&Shade::Dark).unwrap(), "\"dark-ish\"");
        assert!(serde_json::from_str::<Shade>("\"Dark\"").is_err());
        assert_eq!(Shade::parse("light"), Some(Shade::Light));
        assert!(Shade::Light < Shade::Dark);
    }
}
