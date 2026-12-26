use super::Profile;
use std::hint::black_box;

const WORDS_PER_BATCH: usize = 8192;
const MIX_RESULTS: [u64; 4] = [
    0x29f9e773218a74eb,
    0xea4813fb40837afe,
    0xc3b1f48861090e15,
    0x68e8e9229ee7bab4,
];

fn integer(pass: usize) -> Result<u64, String> {
    let i = pass % MIX_RESULTS.len();
    let mut x = black_box(i as u64 + 1);
    for _ in 0..16384 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    if x != MIX_RESULTS[i] {
        return Err(crate::i18n::fmt_tr(
            "Целочисленный тест: получено {0}, ожидалось {1}.",
            &[format!("{x:016X}"), format!("{:016X}", MIX_RESULTS[i])],
        ));
    }
    Ok(16384)
}

fn dot(values: &[f64]) -> Result<u64, String> {
    let values = black_box(values);
    let sum: f64 = values
        .iter()
        .zip(values.iter().rev())
        .map(|(x, y)| x * y)
        .sum();
    // Each group contains 0..255; all products and sums are exactly representable.
    if sum != 2_763_520. * (values.len() / 256) as f64 {
        return Err(crate::i18n::fmt_tr(
            "Скалярное произведение: неверная сумма {0}.",
            &[sum.to_string()],
        ));
    }
    Ok(2 * values.len() as u64)
}

fn matrix(pass: usize) -> Result<u64, String> {
    const N: usize = 16;
    let shift = (pass % 64) as i32;
    let a: [[f64; N]; N] =
        std::array::from_fn(|i| std::array::from_fn(|k| (i + k) as f64 + shift as f64));
    let b: [[f64; N]; N] = std::array::from_fn(|k| std::array::from_fn(|j| k as f64 - j as f64));
    let mut product = [[0.; N]; N];
    for (row, a) in product.iter_mut().zip(black_box(&a)) {
        for (&x, b) in a.iter().zip(black_box(&b)) {
            for (out, &y) in row.iter_mut().zip(b) {
                *out += x * y;
            }
        }
    }
    for (i, row) in black_box(&product).iter().enumerate() {
        for (j, &v) in row.iter().enumerate() {
            let a = i as i32 + shift;
            let j = j as i32;
            let expected = 1240 + (a - j) * 120 - 16 * a * j;
            if v != f64::from(expected) {
                return Err(crate::i18n::fmt_tr(
                    "Матрица [{0},{1}]: получено {2}, ожидалось {3}.",
                    &[
                        i.to_string(),
                        j.to_string(),
                        v.to_string(),
                        expected.to_string(),
                    ],
                ));
            }
        }
    }
    Ok(2 * (N as u64).pow(3))
}

fn sieve(flags: &mut [u8]) -> Result<u64, String> {
    flags.fill(1);
    flags[..2].fill(0);
    for p in 2.. {
        if p * p >= flags.len() {
            break;
        }
        if flags[p] != 0 {
            for n in (p * p..flags.len()).step_by(p) {
                flags[n] = 0;
            }
        }
    }
    if black_box(flags).iter().map(|&v| u32::from(v)).sum::<u32>() != 3512 {
        return Err("Решето: число простых чисел ниже 32768 отличается от 3512.".into());
    }
    Ok(1)
}

fn words(count: usize) -> Result<Vec<u64>, String> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(count)
        .map_err(|e| crate::i18n::fmt_tr("Выделение ОЗУ: {0}", &[e.to_string()]))?;
    buf.resize(count, 0);
    Ok(buf)
}

pub(super) struct Host {
    profile: Profile,
    pass: usize,
    salt: u64,
    cursor: usize,
    phase: usize,
    data: Vec<u64>,
    copy: Vec<u64>,
    floats: Vec<f64>,
    flags: Vec<u8>,
}
impl Host {
    pub fn new(profile: Profile, worker: usize, words_per_worker: usize) -> Result<Self, String> {
        let copy = profile == Profile::RamCopy;
        let count = if copy {
            words_per_worker / 2
        } else {
            words_per_worker
        };
        let floats = if matches!(profile, Profile::Dot | Profile::Combined) {
            (0..4096).map(|i| (i % 256) as f64).collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            profile,
            pass: worker,
            salt: (worker as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15),
            cursor: 0,
            phase: 0,
            data: words(count)?,
            copy: words(if copy { count } else { 0 })?,
            floats,
            flags: if profile == Profile::Primes {
                vec![0; 32768]
            } else {
                Vec::new()
            },
        })
    }
    pub fn batch(&mut self) -> Result<u64, String> {
        let result = match self.profile {
            Profile::Integer => integer(self.pass),
            Profile::Dot | Profile::Combined => dot(&self.floats),
            Profile::Matrix => matrix(self.pass),
            Profile::Primes => sieve(&mut self.flags),
            Profile::RamAddress | Profile::RamInvert | Profile::RamCopy => return self.memory(),
            _ => unreachable!("non-host profile"),
        };
        self.pass = self.pass.wrapping_add(1);
        result
    }
    fn memory(&mut self) -> Result<u64, String> {
        let len = self.data.len();
        let end = (self.cursor + WORDS_PER_BATCH).min(len);
        let salt = self.salt ^ (self.pass as u64).wrapping_mul(0xd6e8feb86659fd93);
        let pattern = |i: usize| (i as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ salt;
        let mut checked = 0;
        if self.phase == 0 {
            for i in self.cursor..end {
                self.data[i] = pattern(i);
            }
        } else if self.profile == Profile::RamCopy && self.phase == 1 {
            self.copy[self.cursor..end].copy_from_slice(black_box(&self.data[self.cursor..end]));
        } else {
            for i in self.cursor..end {
                let reverse = self.profile == Profile::RamInvert && self.phase == 2;
                let index = if reverse { len - 1 - i } else { i };
                let expected = if reverse {
                    !pattern(index)
                } else {
                    pattern(index)
                };
                let value = if self.profile == Profile::RamCopy {
                    self.copy[index]
                } else {
                    self.data[index]
                };
                if value != expected {
                    return Err(crate::i18n::fmt_tr(
                        "ОЗУ: слово {0}, получено {1}, ожидалось {2}.",
                        &[
                            index.to_string(),
                            format!("{value:016X}"),
                            format!("{expected:016X}"),
                        ],
                    ));
                }
                if self.profile == Profile::RamInvert {
                    self.data[index] = !expected;
                }
            }
            checked = (end - self.cursor) as u64 * 8;
        }
        self.cursor = end;
        if end == len {
            self.cursor = 0;
            self.phase += 1;
            let phases = if self.profile == Profile::RamAddress {
                2
            } else {
                3
            };
            if self.phase == phases {
                self.phase = 0;
                self.pass = self.pass.wrapping_add(1);
            }
        }
        Ok(checked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_checks_the_entire_partition_and_detects_a_damaged_word() {
        for profile in [Profile::RamAddress, Profile::RamInvert, Profile::RamCopy] {
            let mut h = Host::new(profile, 2, 2 * (WORDS_PER_BATCH + 3)).unwrap();
            let mut checked = 0;
            while h.pass == 2 {
                checked += h.batch().unwrap();
            }
            let expected =
                h.data.len() as u64 * 8 * if profile == Profile::RamInvert { 2 } else { 1 };
            assert_eq!(checked, expected);
            while h.phase == 0 {
                h.batch().unwrap();
            }
            h.data[1] ^= 1;
            if profile == Profile::RamCopy {
                while h.phase == 1 {
                    h.batch().unwrap();
                }
            }
            assert!(h.batch().unwrap_err().contains("слово 1,"));
        }
    }
}
