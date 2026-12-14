//! 流式声学回放。参数示例 `32 18 12` 依次为步长、左上下文、右上下文，每帧 60 毫秒。
//! 输入小端 u32 新增帧数，最高位标记末包，随后为 560 维 f32 特征。
//! 输出非零帧数和待编码特征。逐帧回送自动语种隐层 512 个 f16，自动、英文各 12 对 (词元 u32, 分数 f32)。
//! 输出零帧表示本包完成。末包另返回总帧数、编码结果，随后清空状态。段间输入零帧退出。

use std::io::{self, ErrorKind, Read, Write};

const INPUT: usize = 560 * 4;
const OUTPUT: usize = 512 * 2 + 2 * 12 * 8;
const PAD: usize = 17;
const MAX: usize = 384;
const LAST: u32 = 1 << 31;

struct Cache {
    step: usize,
    left: usize,
    right: usize,
    history: usize,
    features: Vec<u8>,
    encoded: Vec<u8>,
}

impl Cache {
    fn new(step: usize, left: usize, right: usize) -> io::Result<Self> {
        if !(1..=MAX).contains(&step) || left > step || right > step {
            return Err(io::Error::new(ErrorKind::InvalidInput, "分块参数越界"));
        }
        Ok(Self {
            step,
            left,
            right,
            history: 0,
            features: vec![],
            encoded: vec![],
        })
    }

    fn push(
        &mut self,
        packet: &[u8],
        last: bool,
        mut infer: impl FnMut(&[u8], &mut [u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let n = self.encoded.len() / OUTPUT + self.features.len() / INPUT - self.history;
        if !packet.len().is_multiple_of(INPUT) || n + packet.len() / INPUT > MAX {
            return Err(ErrorKind::InvalidData.into());
        }
        self.features.extend_from_slice(packet);
        loop {
            let ready = self.features.len() / INPUT;
            let step = self.step + if self.encoded.is_empty() { PAD } else { 0 };
            let end = self.history + step;
            let (stop, cut) = if last && ready > self.history {
                (ready, ready)
            } else if ready >= end + self.right {
                (end + self.right, end)
            } else {
                break;
            };
            let mut block = vec![0; stop * OUTPUT];
            infer(&self.features[..stop * INPUT], &mut block)?;
            self.encoded
                .extend_from_slice(&block[self.history * OUTPUT..cut * OUTPUT]);
            self.history = self.left.min(cut);
            self.features.drain(..(cut - self.history) * INPUT);
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut number = || {
        args.next()
            .and_then(|x| x.parse().ok())
            .ok_or(ErrorKind::InvalidInput)
    };
    let mut cache = Cache::new(number()?, number()?, number()?)?;
    let (mut input, mut out) = (io::stdin().lock(), io::stdout().lock());
    let mut size = [0; 4];
    loop {
        input.read_exact(&mut size)?;
        let request = u32::from_le_bytes(size);
        if request == 0 && cache.features.is_empty() && cache.encoded.is_empty() {
            return Ok(());
        }
        let last = request & LAST != 0;
        let n = (request & !LAST) as usize;
        if n > MAX || request == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut packet = vec![0; n * INPUT];
        input.read_exact(&mut packet)?;
        cache.push(&packet, last, |x, y| {
            out.write_all(&((x.len() / INPUT) as u32).to_le_bytes())?;
            out.write_all(x)?;
            out.flush()?;
            input.read_exact(y)
        })?;
        out.write_all(&0u32.to_le_bytes())?;
        if last {
            out.write_all(&((cache.encoded.len() / OUTPUT) as u32).to_le_bytes())?;
            out.write_all(&cache.encoded)?;
            cache = Cache::new(cache.step, cache.left, cache.right)?;
        }
        out.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_packet_reuses_the_committed_prefix() {
        let mut cache = Cache::new(32, 18, 12).unwrap();
        let mut first = vec![0; 61 * INPUT];
        first[31 * INPUT] = 7;
        cache
            .push(&first, false, |_, y| {
                y.fill(1);
                Ok(())
            })
            .unwrap();
        assert_eq!(cache.encoded.len(), 49 * OUTPUT);
        cache
            .push(&vec![0; PAD * INPUT], true, |x, y| {
                assert_eq!(x.len(), (18 + 12 + PAD) * INPUT);
                assert_eq!(x[0], 7);
                y.fill(2);
                Ok(())
            })
            .unwrap();
        let (prefix, tail) = cache.encoded.split_at(49 * OUTPUT);
        assert!(prefix.iter().all(|&v| v == 1));
        assert_eq!(tail.len(), (12 + PAD) * OUTPUT);
        assert!(tail.iter().all(|&v| v == 2));
    }

    #[test]
    fn rejects_partial_frames_and_excessive_context_before_inference() {
        assert!(Cache::new(0, 0, 0).is_err());
        assert!(Cache::new(32, 33, 0).is_err());
        let mut cache = Cache::new(32, 18, 12).unwrap();
        for bytes in [1, (MAX + 1) * INPUT] {
            assert!(
                cache
                    .push(&vec![0; bytes], true, |_, _| unreachable!())
                    .is_err()
            );
        }
    }

    #[test]
    fn keeps_each_frame_once_and_bounds_final_work() {
        for n in [1, 17, 60, 61, 62, 191, MAX] {
            let mut cache = Cache::new(32, 18, 12).unwrap();
            let mut frames = vec![0; n * INPUT];
            for (i, f) in frames.chunks_exact_mut(INPUT).enumerate() {
                f[..4].copy_from_slice(&(i as u32).to_le_bytes());
            }
            let mirror = |x: &[u8], y: &mut [u8]| {
                assert!(x.len() <= 62 * INPUT);
                for (a, b) in x.chunks_exact(INPUT).zip(y.chunks_exact_mut(OUTPUT)) {
                    b[..4].copy_from_slice(&a[..4]);
                }
                Ok(())
            };
            for packet in frames.chunks(5 * INPUT) {
                cache.push(packet, false, mirror).unwrap();
            }
            cache.push(&[], true, mirror).unwrap();
            assert_eq!(cache.encoded.len(), n * OUTPUT);
            for (i, x) in cache.encoded.chunks_exact(OUTPUT).enumerate() {
                assert_eq!(x[..4], (i as u32).to_le_bytes());
            }
        }
    }
}
