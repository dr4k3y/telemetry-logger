//! Game-neutral description of a numeric channel inside a raw page. Each game
//! crate lists its channels with these; the viewer only sees this type.

/// Binary type of a raw value (little endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    F32,
    F64,
    I32,
    U32,
    I16,
    U16,
    I8,
    U8,
}

impl ValueKind {
    pub const fn size(self) -> usize {
        match self {
            ValueKind::F64 => 8,
            ValueKind::F32 | ValueKind::I32 | ValueKind::U32 => 4,
            ValueKind::I16 | ValueKind::U16 => 2,
            ValueKind::I8 | ValueKind::U8 => 1,
        }
    }
}

/// One numeric value inside a page: `value = raw * scale + add`.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// Page (shared memory block) the value is read from, e.g. `physics`.
    pub page: &'static str,
    /// Group shown in the channel list (the struct field; arrays give several channels).
    pub group: &'static str,
    /// Display name, e.g. `wheel_load FL`. Unique within a game.
    pub name: String,
    pub offset: usize,
    pub kind: ValueKind,
    pub unit: &'static str,
    pub scale: f32,
    pub add: f32,
}

impl Channel {
    /// Converted value of this channel in a raw page (NaN if the page is too short).
    #[inline]
    pub fn value(&self, page: &[u8]) -> f32 {
        let Some(b) = page.get(self.offset..self.offset + self.kind.size()) else {
            return f32::NAN;
        };
        let raw = match self.kind {
            ValueKind::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            ValueKind::F64 => {
                f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
            }
            ValueKind::I32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            ValueKind::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            ValueKind::I16 => f32::from(i16::from_le_bytes([b[0], b[1]])),
            ValueKind::U16 => f32::from(u16::from_le_bytes([b[0], b[1]])),
            ValueKind::I8 => f32::from(b[0] as i8),
            ValueKind::U8 => f32::from(b[0]),
        };
        raw * self.scale + self.add
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(offset: usize, kind: ValueKind, scale: f32, add: f32) -> Channel {
        Channel {
            page: "p",
            group: "g",
            name: "n".into(),
            offset,
            kind,
            unit: "",
            scale,
            add,
        }
    }

    #[test]
    fn decodes_every_kind() {
        let mut page = vec![0u8; 16];
        page[0..4].copy_from_slice(&1.5f32.to_le_bytes());
        page[4..12].copy_from_slice(&(-2.25f64).to_le_bytes());
        page[12..14].copy_from_slice(&(-3i16).to_le_bytes());
        page[14] = 200;
        assert_eq!(ch(0, ValueKind::F32, 2.0, 1.0).value(&page), 4.0);
        assert_eq!(ch(4, ValueKind::F64, 1.0, 0.0).value(&page), -2.25);
        assert_eq!(ch(12, ValueKind::I16, 1.0, 0.0).value(&page), -3.0);
        assert_eq!(ch(14, ValueKind::U8, 1.0, 0.0).value(&page), 200.0);
        assert_eq!(ch(14, ValueKind::I8, 1.0, 0.0).value(&page), -56.0);
        assert!(ch(14, ValueKind::F32, 1.0, 0.0).value(&page).is_nan());
    }
}
