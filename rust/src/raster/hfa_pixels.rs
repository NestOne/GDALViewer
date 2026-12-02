use anyhow::{Context, Result, bail, ensure};

#[derive(Clone, Copy)]
pub(super) struct PixelType(u16);

impl PixelType {
    pub(super) fn new(code: u16) -> Result<Self> {
        ensure!(code <= 12, "未知的 Imagine 像元类型 {code}");
        Ok(Self(code))
    }

    pub(super) fn name(self) -> &'static str {
        match self.0 {
            0..=3 => "Byte",
            4 => "Int8",
            5 => "UInt16",
            6 => "Int16",
            7 => "UInt32",
            8 => "Int32",
            9 => "Float32",
            10 => "Float64",
            11 => "CFloat32",
            _ => "CFloat64",
        }
    }

    pub(super) fn bits(self) -> usize {
        [1, 2, 4, 8, 8, 16, 16, 32, 32, 32, 64, 64, 128][self.0 as usize]
    }

    pub(super) fn sample(self, bytes: &[u8], index: usize) -> Option<f64> {
        let bits = self.bits();
        if bits < 8 {
            return Some(f64::from(packed(bytes, index, bits)?));
        }
        let start = index.checked_mul(bits / 8)?;
        let data = bytes.get(start..start + bits / 8)?;
        Some(match self.0 {
            3 => f64::from(data[0]),
            4 => f64::from(data[0] as i8),
            5 => f64::from(u16::from_le_bytes(data[..2].try_into().ok()?)),
            6 => f64::from(i16::from_le_bytes(data[..2].try_into().ok()?)),
            7 => f64::from(u32::from_le_bytes(data[..4].try_into().ok()?)),
            8 => f64::from(i32::from_le_bytes(data[..4].try_into().ok()?)),
            9 | 11 => f64::from(f32::from_le_bytes(data[..4].try_into().ok()?)),
            _ => f64::from_le_bytes(data[..8].try_into().ok()?),
        })
    }

    pub(super) fn is_complex(self) -> bool {
        self.0 >= 11
    }

    pub(super) fn uncompress(
        self,
        bytes: &[u8],
        pixels: usize,
        output: &mut Vec<u32>,
    ) -> Result<()> {
        ensure!(self.0 <= 9, "Imagine 的 {} 压缩像元无法预览", self.name());
        ensure!(bytes.len() >= 13, "Imagine 压缩块头不完整");
        ensure!(
            pixels <= 64 * 1024 * 1024,
            "Imagine 压缩块解码后超过 256 MiB"
        );
        let minimum = u32::from_le_bytes(bytes[..4].try_into()?);
        let runs = i32::from_le_bytes(bytes[4..8].try_into()?);
        let start = u32::from_le_bytes(bytes[8..12].try_into()?) as usize;
        let bits = usize::from(bytes[12]);
        ensure!(
            matches!(bits, 0 | 1 | 2 | 4 | 8 | 16 | 32),
            "未知的 Imagine 压缩位宽 {bits}"
        );
        output.clear();
        output
            .try_reserve_exact(pixels)
            .context("Imagine 压缩块内存不足")?;

        // -1 stores packed differences directly after the header. Other blocks store a
        // variable-length repeat count per difference, ahead of the packed value stream.
        if runs == -1 {
            let values = &bytes[13..];
            ensure!(
                values.len() >= (pixels * bits).div_ceil(8),
                "Imagine 压缩块的样本不完整"
            );
            output.extend(
                (0..pixels)
                    .map(|i| minimum.wrapping_add(packed(values, i, bits).unwrap_or_default())),
            );
            return Ok(());
        }
        ensure!(
            runs >= 0 && (13..=bytes.len()).contains(&start),
            "Imagine 压缩块的运行长度无效"
        );
        let (counters, values) = bytes.split_at(start);
        let mut count_bytes = counters[13..].iter().copied();
        for i in 0..runs as usize {
            let first = count_bytes.next().context("Imagine 压缩块缺少重复次数")?;
            let mut copies = usize::from(first & 0x3f);
            for _ in 0..first >> 6 {
                copies = copies * 256
                    + usize::from(
                        count_bytes
                            .next()
                            .context("Imagine 压缩块的重复次数不完整")?,
                    );
            }
            let delta = packed(values, i, bits).context("Imagine 压缩块的样本不完整")?;
            output.resize(
                (output.len() + copies).min(pixels),
                minimum.wrapping_add(delta),
            );
        }
        if output.len() != pixels {
            bail!("Imagine 压缩块解码像元数为 {}，应为 {pixels}", output.len());
        }
        Ok(())
    }

    pub(super) fn compressed_sample(self, bits: u32) -> f64 {
        // Imagine represents compressed Float32 as differences between raw 32-bit words.
        match self.0 {
            0..=2 => f64::from(bits & ((1 << self.bits()) - 1)),
            3 => f64::from(bits as u8),
            4 => f64::from(bits as i8),
            5 => f64::from(bits as u16),
            6 => f64::from(bits as i16),
            7 => f64::from(bits),
            8 => f64::from(bits as i32),
            _ => f64::from(f32::from_bits(bits)),
        }
    }
}

fn packed(bytes: &[u8], index: usize, bits: usize) -> Option<u32> {
    let start = index.checked_mul(bits)?;
    let at = start / 8;
    Some(match bits {
        0 => 0,
        1 | 2 | 4 => u32::from((*bytes.get(at)? >> (start % 8)) & ((1 << bits) - 1)),
        8 => u32::from(*bytes.get(at)?),
        16 => u32::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?)),
        32 => u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?),
        _ => return None,
    })
}
