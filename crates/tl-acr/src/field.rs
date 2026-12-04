//! Runtime description of struct fields, generated together with the structs.
//!
//! Used by diagnostics (dump/diff of raw pages) and later by the decoder to
//! turn raw frames into named channels.

/// Element type of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    F32,
    I32,
    /// UTF-16 code unit (`wchar_t`); arrays of these are strings.
    WChar,
}

impl FieldKind {
    pub const fn size(self) -> usize {
        match self {
            FieldKind::F32 | FieldKind::I32 => 4,
            FieldKind::WChar => 2,
        }
    }
}

/// One field of a shared memory struct.
#[derive(Debug, Clone, Copy)]
pub struct FieldDesc {
    pub name: &'static str,
    pub offset: usize,
    pub kind: FieldKind,
    /// Number of elements (1 for scalars, product of dimensions for arrays).
    pub count: usize,
}

impl FieldDesc {
    /// Padding fields exist only to make the Rust layout explicit.
    pub fn is_padding(&self) -> bool {
        self.name.starts_with('_')
    }

    pub const fn byte_len(&self) -> usize {
        self.kind.size() * self.count
    }

    /// Bytes of this field inside a raw page.
    pub fn bytes<'a>(&self, page: &'a [u8]) -> &'a [u8] {
        &page[self.offset..self.offset + self.byte_len()]
    }

    /// Human-readable value of this field from a raw page.
    pub fn format(&self, page: &[u8]) -> String {
        let b = self.bytes(page);
        match self.kind {
            FieldKind::WChar => {
                let units: Vec<u16> = b
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                format!("{:?}", crate::wstr(&units))
            }
            FieldKind::F32 | FieldKind::I32 => {
                let vals: Vec<String> = b
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| {
                        let raw = [c[0], c[1], c[2], c[3]];
                        if self.kind == FieldKind::F32 {
                            format!("{}", f32::from_le_bytes(raw))
                        } else {
                            format!("{}", i32::from_le_bytes(raw))
                        }
                    })
                    .collect();
                if vals.len() == 1 {
                    vals[0].clone()
                } else {
                    format!("[{}]", vals.join(", "))
                }
            }
        }
    }
}

/// Maps a Rust field type to its [`FieldKind`] and element count.
pub trait FieldType {
    const KIND: FieldKind;
    const COUNT: usize;
}

impl FieldType for f32 {
    const KIND: FieldKind = FieldKind::F32;
    const COUNT: usize = 1;
}

impl FieldType for i32 {
    const KIND: FieldKind = FieldKind::I32;
    const COUNT: usize = 1;
}

impl FieldType for u16 {
    const KIND: FieldKind = FieldKind::WChar;
    const COUNT: usize = 1;
}

impl<T: FieldType, const N: usize> FieldType for [T; N] {
    const KIND: FieldKind = T::KIND;
    const COUNT: usize = N * T::COUNT;
}

/// Define a `#[repr(C)]` shared-memory struct together with its
/// `FIELDS: &[FieldDesc]` table.
///
/// The structs are written with explicit `_padN` fields instead of
/// `#[repr(packed(4))]`, which keeps them free of implicit padding so they can
/// derive zerocopy's `IntoBytes` (the derive fails to compile if the layout
/// assumptions are wrong).
macro_rules! shm_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $( $(#[$fmeta:meta])* pub $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr(C)]
        #[derive(Clone, Copy, ::zerocopy::FromBytes, ::zerocopy::IntoBytes,
                 ::zerocopy::KnownLayout, ::zerocopy::Immutable)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty ),*
        }

        impl $name {
            /// Description of every field, in declaration order.
            pub const FIELDS: &'static [$crate::field::FieldDesc] = &[
                $( $crate::field::FieldDesc {
                    name: stringify!($field),
                    offset: ::core::mem::offset_of!($name, $field),
                    kind: <$ty as $crate::field::FieldType>::KIND,
                    count: <$ty as $crate::field::FieldType>::COUNT,
                } ),*
            ];
        }
    };
}

pub(crate) use shm_struct;

#[cfg(test)]
mod tests {
    use zerocopy::{FromZeros, IntoBytes};

    use super::*;
    use crate::{Physics, Static};

    fn field(fields: &[FieldDesc], name: &str) -> FieldDesc {
        *fields.iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn formats_scalars_arrays_and_strings() {
        let mut p = Physics::new_zeroed();
        p.gear = 3;
        p.gas = 0.5;
        p.wheel_load = [1.0, 2.0, 3.0, 4.5];
        let raw = p.as_bytes();
        assert_eq!(field(Physics::FIELDS, "gear").format(raw), "3");
        assert_eq!(field(Physics::FIELDS, "gas").format(raw), "0.5");
        let load = field(Physics::FIELDS, "wheel_load");
        assert_eq!((load.count, load.byte_len()), (4, 16));
        assert_eq!(load.bytes(raw).len(), 16);
        assert_eq!(load.format(raw), "[1, 2, 3, 4.5]");

        let mut s = Static::new_zeroed();
        for (d, c) in s.track.iter_mut().zip("Sanremo".encode_utf16()) {
            *d = c;
        }
        let track = field(Static::FIELDS, "track");
        assert_eq!(track.kind, FieldKind::WChar);
        assert_eq!(track.format(s.as_bytes()), "\"Sanremo\"");
    }

    #[test]
    fn fields_tile_the_page_without_gaps() {
        for page in crate::Page::ALL {
            let fields = page.fields();
            let mut end = 0;
            for f in fields {
                assert_eq!(f.offset, end, "{} in {}", f.name, page.name());
                end = f.offset + f.byte_len();
            }
            assert_eq!(end, page.size(), "{}", page.name());
        }
    }
}
