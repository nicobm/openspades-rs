//! Port of `Sources/Core/CpuID.*` (WTFPL in the original).
//!
//! Replaces the inline assembly/`<intrin.h>` implementation with Rust
//! `std::arch` CPUID/XGETBV intrinsics. On non-x86 targets every feature is
//! reported as unsupported, like the original's fallback class.

use std::string::String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CpuFeature {
    Mmx,
    Sse,
    Sse2,
    Sse3,
    Ssse3,
    Fma,
    Avx,
    Avx2,
    Avx512Cd,
    Avx512Er,
    Avx512Pf,
    Avx512F,
    SimultaneousMt,
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[derive(Debug, Clone)]
pub struct CpuId {
    vendor: String,
    brand: String,
    feature_ecx: u32,
    feature_edx: u32,
    subfeature: u32,
    info: String,
    feature_xcr0_avx: bool,
    feature_xcr0_avx512: bool,
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
impl Default for CpuId {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
impl CpuId {
    pub fn new() -> Self {
        let mut vendor = String::new();
        let mut brand = String::from("Unknown");
        let mut feature_ecx = 0;
        let mut feature_edx = 0;
        let mut subfeature = 0;
        let mut feature_xcr0_avx = false;
        let mut feature_xcr0_avx512 = false;

        let leaf0 = cpuid(0);
        let max_std_level = leaf0[0];
        let vendor_bytes = [
            leaf0[1] as u8,
            (leaf0[1] >> 8) as u8,
            (leaf0[1] >> 16) as u8,
            (leaf0[1] >> 24) as u8,
            leaf0[3] as u8,
            (leaf0[3] >> 8) as u8,
            (leaf0[3] >> 16) as u8,
            (leaf0[3] >> 24) as u8,
            leaf0[2] as u8,
            (leaf0[2] >> 8) as u8,
            (leaf0[2] >> 16) as u8,
            (leaf0[2] >> 24) as u8,
        ];
        vendor.push_str(&String::from_utf8_lossy(&vendor_bytes));

        if max_std_level >= 1 {
            let leaf1 = cpuid(1);
            feature_ecx = leaf1[2];
            feature_edx = leaf1[3];

            // XSAVE/OSXSAVE: only trust XCR0 when the OS saves AVX state.
            if feature_ecx & (1 << 28) != 0
                && feature_ecx & (1 << 26) != 0
                && feature_ecx & (1 << 27) != 0
            {
                let xcr0 = xgetbv0();
                feature_xcr0_avx = (xcr0 & 6) == 6;
                feature_xcr0_avx512 = (xcr0 & 0xe0) == 0xe0;
            }
        }

        if cpuid(0x8000_0000)[0] >= 0x8000_0004 {
            let mut bytes = Vec::with_capacity(48);
            for leaf in [0x8000_0002, 0x8000_0003, 0x8000_0004] {
                let regs = cpuid(leaf);
                for value in regs {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            brand = String::from_utf8_lossy(&bytes).trim_end_matches('\0').to_string();
        }

        if max_std_level >= 7 {
            subfeature = cpuid(7)[1];
        }

        Self {
            vendor,
            brand,
            feature_ecx,
            feature_edx,
            subfeature,
            info: String::from("(none)"),
            feature_xcr0_avx,
            feature_xcr0_avx512,
        }
    }

    pub fn supports(&self, feature: CpuFeature) -> bool {
        match feature {
            CpuFeature::Mmx => self.feature_edx & (1 << 23) != 0,
            CpuFeature::Sse => self.feature_edx & (1 << 25) != 0,
            CpuFeature::Sse2 => self.feature_edx & (1 << 26) != 0,
            CpuFeature::Sse3 => self.feature_ecx & (1 << 0) != 0,
            CpuFeature::Ssse3 => self.feature_ecx & (1 << 9) != 0,
            CpuFeature::Fma => self.feature_ecx & (1 << 12) != 0,
            CpuFeature::Avx => self.feature_xcr0_avx,
            CpuFeature::Avx2 => self.feature_xcr0_avx && self.subfeature & (1 << 5) != 0,
            CpuFeature::Avx512Cd => {
                self.feature_xcr0_avx512 && self.subfeature & (1 << 28) != 0
            }
            CpuFeature::Avx512Er => {
                self.feature_xcr0_avx512 && self.subfeature & (1 << 27) != 0
            }
            CpuFeature::Avx512Pf => {
                self.feature_xcr0_avx512 && self.subfeature & (1 << 26) != 0
            }
            CpuFeature::Avx512F => {
                self.feature_xcr0_avx512 && self.subfeature & (1 << 16) != 0
            }
            CpuFeature::SimultaneousMt => self.feature_edx & (1 << 28) != 0,
        }
    }

    pub fn vendor_id(&self) -> &str {
        &self.vendor
    }

    pub fn brand(&self) -> &str {
        &self.brand
    }

    pub fn misc_info(&self) -> &str {
        &self.info
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn cpuid(leaf: u32) -> [u32; 4] {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::__cpuid;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::__cpuid;

    let result = unsafe { __cpuid(leaf) };
    [result.eax, result.ebx, result.ecx, result.edx]
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "xsave")]
unsafe fn xgetbv0_xsave() -> u64 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::_xgetbv;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::_xgetbv;
    unsafe { _xgetbv(0) }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn xgetbv0() -> u32 {
    // SAFETY: the caller checks OSXSAVE/XSAVE CPUID bits; XGETBV is available
    // exactly when those bits are set.
    unsafe { xgetbv0_xsave() as u32 }
}

#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
#[derive(Debug, Clone, Default)]
pub struct CpuId {
    info: String,
}

#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
impl CpuId {
    pub fn new() -> Self {
        Self {
            info: String::from("(none)"),
        }
    }

    pub fn supports(&self, _feature: CpuFeature) -> bool {
        false
    }

    pub fn vendor_id(&self) -> &str {
        "Unknown"
    }

    pub fn brand(&self) -> &str {
        "Unknown"
    }

    pub fn misc_info(&self) -> &str {
        "(none)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_plausible_cpu() {
        let cpu = CpuId::new();
        assert!(!cpu.vendor_id().is_empty());
        assert!(!cpu.brand().is_empty());
        assert_eq!(cpu.misc_info(), "(none)");
        // Any x86_64 CPU has SSE2; the non-x86 fallback returns false and the
        // assertion below is only compiled for x86 targets.
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        assert!(cpu.supports(CpuFeature::Sse2));
    }
}
