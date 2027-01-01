//! Arithmetic with large numbers, modulo an odd one. It is only used to check signatures, where nothing
//! is secret: how long it takes depends on the numbers.

/// From the lowest part to the highest one.
pub type Number<const N: usize> = [u64; N];

/// `None` if it does not fit.
pub fn from_bytes<const N: usize>(bytes: &[u8]) -> Option<Number<N>> {
    let mut number = [0; N];
    for (i, &byte) in bytes.iter().rev().enumerate() {
        match number.get_mut(i / 8) {
            Some(part) => *part |= u64::from(byte) << (i % 8 * 8),
            None if byte == 0 => {}
            None => return None,
        }
    }
    Some(number)
}

pub fn is_less<const N: usize>(a: &Number<N>, b: &Number<N>) -> bool {
    a.iter().rev().lt(b.iter().rev())
}

pub fn is_zero<const N: usize>(a: &Number<N>) -> bool {
    a.iter().all(|&part| part == 0)
}

/// Returns also whether one is carried.
pub fn add<const N: usize>(a: &Number<N>, b: &Number<N>) -> (Number<N>, bool) {
    let mut carry = false;
    let sum = core::array::from_fn(|i| {
        let (sum, first) = a[i].overflowing_add(b[i]);
        let (sum, second) = sum.overflowing_add(carry.into());
        carry = first || second;
        sum
    });
    (sum, carry)
}

/// If it is negative, 2^(64 · N) is added.
pub fn subtract<const N: usize>(a: &Number<N>, b: &Number<N>) -> Number<N> {
    let mut borrow = false;
    core::array::from_fn(|i| {
        let (rest, first) = a[i].overflowing_sub(b[i]);
        let (rest, second) = rest.overflowing_sub(borrow.into());
        borrow = first || second;
        rest
    })
}

/// A modulus, ready to multiply without dividing (Montgomery). The numbers that it multiplies have
/// another form, which `enter` gives and `leave` takes away; adding and comparing are the same in both.
pub struct Modulus<const N: usize> {
    pub value: Number<N>,
    /// Minus the inverse of its lowest part.
    inverse: u64,
    /// 1, in the other form.
    pub one: Number<N>,
    /// What changes the form of a number, when multiplying.
    change: Number<N>,
}

impl<const N: usize> Modulus<N> {
    /// `None` if it is not odd, or is 1.
    pub fn new(value: Number<N>) -> Option<Self> {
        let mut one = [0; N];
        one[0] = 1;
        if value[0] & 1 == 0 || value == one {
            return None;
        }
        // Each round doubles how many bits are right.
        let inverse = (0..6).fold(1u64, |inverse, _| {
            inverse.wrapping_mul(2u64.wrapping_sub(value[0].wrapping_mul(inverse)))
        });
        let mut modulus = Self {
            value,
            inverse: inverse.wrapping_neg(),
            one,
            change: one,
        };
        let double = |number, times| (0..times).fold(number, |x, _| modulus.add(&x, &x));
        let one = double(one, 64 * N);
        let change = double(one, 64 * N);
        (modulus.one, modulus.change) = (one, change);
        Some(modulus)
    }

    pub fn add(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let (sum, is_carried) = add(a, b);
        if is_carried || !is_less(&sum, &self.value) {
            subtract(&sum, &self.value)
        } else {
            sum
        }
    }

    pub fn subtract(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let rest = subtract(a, b);
        if is_less(a, b) {
            add(&rest, &self.value).0
        } else {
            rest
        }
    }

    /// Both in the other form, and the result too.
    pub fn multiply(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let mut sum = [0; N];
        let mut top = 0;
        for &b in b {
            let mut carry = 0;
            for (sum, &a) in sum.iter_mut().zip(a) {
                (*sum, carry) = step(*sum, a, b, carry);
            }
            let high = u128::from(top) + u128::from(carry);
            // Adding this many times the modulus leaves the lowest part at zero, and it is dropped.
            let times = sum[0].wrapping_mul(self.inverse);
            let (_, mut carry) = step(sum[0], times, self.value[0], 0);
            for i in 1..N {
                (sum[i - 1], carry) = step(sum[i], times, self.value[i], carry);
            }
            let high = high + u128::from(carry);
            sum[N - 1] = high as u64;
            top = (high >> 64) as u64;
        }
        if top != 0 || !is_less(&sum, &self.value) {
            subtract(&sum, &self.value)
        } else {
            sum
        }
    }

    pub fn enter(&self, number: &Number<N>) -> Number<N> {
        self.multiply(number, &self.change)
    }

    pub fn leave(&self, number: &Number<N>) -> Number<N> {
        let mut one = [0; N];
        one[0] = 1;
        self.multiply(number, &one)
    }

    /// `base` and the result are in the other form; the exponent is not.
    pub fn power(&self, base: &Number<N>, exponent: &[u64]) -> Number<N> {
        let mut result = self.one;
        for i in (0..exponent.len() * 64).rev() {
            result = self.multiply(&result, &result);
            if exponent[i / 64] >> (i % 64) & 1 != 0 {
                result = self.multiply(&result, base);
            }
        }
        result
    }

    /// The modulus must be a prime number. In the other form, like the result.
    pub fn invert(&self, number: &Number<N>) -> Number<N> {
        let mut two = [0; N];
        two[0] = 2;
        self.power(number, &subtract(&self.value, &two))
    }
}

/// `sum + a · b + carry`, and what is carried. It always fits.
fn step(sum: u64, a: u64, b: u64, carry: u64) -> (u64, u64) {
    let all = u128::from(a) * u128::from(b) + u128::from(sum) + u128::from(carry);
    (all as u64, (all >> 64) as u64)
}
