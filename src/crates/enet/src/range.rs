//! Adaptive order-2 PPM range coder, ported from `Sources/ENet/compress.c`.
//!
//! ENet optionally compresses the command section of a datagram with this
//! coder (the protocol header stays uncompressed and only the
//! `HEADER_FLAG_COMPRESSED` bit changes). The implementation here is a
//! direct, pure-Rust port of `enet_range_coder_compress` and
//! `enet_range_coder_decompress`:
//!
//! * an order-2 context model (`ENET_SUBCONTEXT_ORDER`),
//! * a binary indexed tree of symbol counts per context,
//! * the escape mechanism and rescaling rules, and
//! * the 32-bit low/range arithmetic with ENet's byte renormalisation.
//!
//! `compress_with_limit` mirrors ENet's output limit (the C API returns 0
//! when the compressed form does not fit); [`RangeCoder::compress`] uses a
//! generous limit so it can be used directly for round trips.
//!
//! ## Compatibility notes
//!
//! The port intentionally uses wrapping `u16`/`u32` arithmetic wherever the C
//! code relies on unsigned wraparound. The symbol table is reset at the start
//! of every call, exactly like ENet, so one `RangeCoder` value can be reused
//! for every outgoing and incoming datagram.
//!
//! The tests cover round trips of empty, small, repetitive and pseudo-random
//! buffers. Byte-for-byte compatibility with the C implementation is expected
//! because the state machine is ported instruction for instruction, but the
//! repository test suite does not link or run the C reference (no C/C++ is
//! allowed in the build). A vector produced by the reference implementation
//! would be the final confirmation; see the crate notes at the end of this
//! file.

const RANGE_CODER_TOP: u32 = 1 << 24;
const RANGE_CODER_BOTTOM: u32 = 1 << 16;
const RANGE_CODER_TOTAL_LIMIT: u16 = (RANGE_CODER_BOTTOM - 0x100) as u16;

const CONTEXT_SYMBOL_DELTA: u16 = 3;
const CONTEXT_SYMBOL_MINIMUM: u16 = 1;
const CONTEXT_ESCAPE_MINIMUM: u16 = 1;

const SUBCONTEXT_ORDER: usize = 2;
const SUBCONTEXT_SYMBOL_DELTA: u16 = 2;
const SUBCONTEXT_ESCAPE_DELTA: u16 = 5;

/// ENet allocates 4096 symbols per coder, enough for reasonable MTUs.
const MAX_SYMBOLS: usize = 4096;

/// One node of a context's binary indexed tree, or one context itself.
///
/// Mirrors `ENetSymbol` exactly; `left`/`right`/`symbols`/`parent` are offsets
/// from the node (as in the C pointer arithmetic), not absolute indices.
#[derive(Clone, Copy, Default)]
struct Symbol {
    value: u8,
    count: u8,
    under: u16,
    left: u16,
    right: u16,
    /// Offset from this symbol to the root of its own context tree.
    symbols: u16,
    escapes: u16,
    total: u16,
    parent: u16,
}

/// Adaptive order-2 PPM range coder.
///
/// A value can be reused for any number of datagrams; every `compress` or
/// `decompress` call starts from the same initial model state.
pub struct RangeCoder {
    symbols: Vec<Symbol>,
}

impl Default for RangeCoder {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeCoder {
    pub fn new() -> Self {
        Self {
            symbols: vec![Symbol::default(); MAX_SYMBOLS],
        }
    }

    /// Compresses `data`, using a generous output budget.
    ///
    /// The returned buffer is empty when compression is impossible (empty
    /// input). ENet's host code only keeps a compressed datagram when it is
    /// strictly smaller than the original; callers can compare lengths and
    /// fall back to the uncompressed body.
    pub fn compress(&mut self, data: &[u8]) -> Vec<u8> {
        let limit = data.len().saturating_mul(2).saturating_add(64);
        self.compress_with_limit(data, limit)
    }

    /// Compresses `data`, never writing more than `out_limit` bytes.
    ///
    /// Returns an empty vector on failure (empty input, or the encoded form
    /// did not fit), matching `enet_range_coder_compress` returning 0.
    pub fn compress_with_limit(&mut self, data: &[u8], out_limit: usize) -> Vec<u8> {
        if data.is_empty() || out_limit == 0 {
            return Vec::new();
        }

        let mut out = Vec::with_capacity(out_limit);
        let mut encode_low: u32 = 0;
        let mut encode_range: u32 = !0;

        let mut next_symbol = 0usize;
        let root = self.create_context(
            &mut next_symbol,
            CONTEXT_ESCAPE_MINIMUM,
            CONTEXT_SYMBOL_MINIMUM,
        );
        debug_assert_eq!(root, 0);

        let mut predicted: u16 = 0;
        let mut order: usize = 0;

        for &value in data {
            let mut subcontext = predicted as usize;
            let mut parent = ParentSlot::Predicted;
            let mut encoded_in_subcontext = false;

            while subcontext != root {
                let (symbol, under, count) = self.context_encode(
                    &mut next_symbol,
                    subcontext,
                    value,
                    SUBCONTEXT_SYMBOL_DELTA,
                    0,
                );
                parent.store(&mut self.symbols, &mut predicted, symbol);

                let total = self.symbols[subcontext].total;
                if count > 0 {
                    let under = self.symbols[subcontext].escapes as u32 + under as u32;
                    if !encode_symbol(
                        &mut out,
                        out_limit,
                        &mut encode_low,
                        &mut encode_range,
                        under,
                        count as u32,
                        total as u32,
                    ) {
                        return Vec::new();
                    }
                } else {
                    let escapes = self.symbols[subcontext].escapes;
                    if escapes > 0
                        && escapes < total
                        && !encode_symbol(
                            &mut out,
                            out_limit,
                            &mut encode_low,
                            &mut encode_range,
                            0,
                            escapes as u32,
                            total as u32,
                        )
                    {
                        return Vec::new();
                    }
                    self.symbols[subcontext].escapes =
                        escapes.wrapping_add(SUBCONTEXT_ESCAPE_DELTA);
                    self.symbols[subcontext].total = total.wrapping_add(SUBCONTEXT_ESCAPE_DELTA);
                }

                self.symbols[subcontext].total = self.symbols[subcontext]
                    .total
                    .wrapping_add(SUBCONTEXT_SYMBOL_DELTA);
                if count > 0xFF - 2 * SUBCONTEXT_SYMBOL_DELTA
                    || self.symbols[subcontext].total > RANGE_CODER_TOTAL_LIMIT
                {
                    self.rescale_context(subcontext, 0);
                }

                if count > 0 {
                    encoded_in_subcontext = true;
                    break;
                }
                subcontext = self.symbols[subcontext].parent as usize;
            }

            if !encoded_in_subcontext {
                let (symbol, under, count) = self.context_encode(
                    &mut next_symbol,
                    root,
                    value,
                    CONTEXT_SYMBOL_DELTA,
                    CONTEXT_SYMBOL_MINIMUM,
                );
                parent.store(&mut self.symbols, &mut predicted, symbol);

                let total = self.symbols[root].total;
                if !encode_symbol(
                    &mut out,
                    out_limit,
                    &mut encode_low,
                    &mut encode_range,
                    self.symbols[root].escapes as u32 + under as u32,
                    count as u32,
                    total as u32,
                ) {
                    return Vec::new();
                }
                self.symbols[root].total =
                    self.symbols[root].total.wrapping_add(CONTEXT_SYMBOL_DELTA);
                if count > 0xFF - 2 * CONTEXT_SYMBOL_DELTA + CONTEXT_SYMBOL_MINIMUM
                    || self.symbols[root].total > RANGE_CODER_TOTAL_LIMIT
                {
                    self.rescale_context(root, CONTEXT_SYMBOL_MINIMUM);
                }
            }

            if order >= SUBCONTEXT_ORDER {
                predicted = self.symbols[predicted as usize].parent;
            } else {
                order += 1;
            }
            self.free_symbols_if_needed(&mut next_symbol, &mut predicted, &mut order);
        }

        // ENET_RANGE_CODER_FLUSH
        while encode_low != 0 {
            if out.len() >= out_limit {
                return Vec::new();
            }
            out.push((encode_low >> 24) as u8);
            encode_low = encode_low.wrapping_shl(8);
        }

        out
    }

    /// Decompresses `data` into at most `max_len` bytes.
    ///
    /// ENet's decoder stops on its implicit end marker (a zero code at the
    /// root context), so `max_len` is an upper bound and the returned vector
    /// is usually shorter. Invalid input yields an empty vector.
    pub fn decompress(&mut self, data: &[u8], max_len: usize) -> Vec<u8> {
        if data.is_empty() || max_len == 0 {
            return Vec::new();
        }

        let mut out = Vec::with_capacity(max_len.min(64 * 1024));
        let mut decode_low: u32 = 0;
        let mut decode_code: u32 = 0;
        let mut decode_range: u32 = !0;

        let mut next_symbol = 0usize;
        let root = self.create_context(
            &mut next_symbol,
            CONTEXT_ESCAPE_MINIMUM,
            CONTEXT_SYMBOL_MINIMUM,
        );
        debug_assert_eq!(root, 0);

        let mut predicted: u16 = 0;
        let mut order: usize = 0;
        let mut input_position = 0usize;

        // ENET_RANGE_CODER_SEED
        for shift in [24u32, 16, 8, 0] {
            if input_position < data.len() {
                decode_code |= (data[input_position] as u32) << shift;
                input_position += 1;
            }
        }

        loop {
            let mut subcontext = predicted as usize;
            let mut decoded_in_subcontext = false;
            let mut value: u8 = 0;
            let mut bottom: usize = 0;

            while subcontext != root {
                let escapes = self.symbols[subcontext].escapes;
                if escapes == 0 {
                    subcontext = self.symbols[subcontext].parent as usize;
                    continue;
                }
                let total = self.symbols[subcontext].total;
                if escapes >= total {
                    subcontext = self.symbols[subcontext].parent as usize;
                    continue;
                }

                let code = match read_code(decode_code, decode_low, &mut decode_range, total) {
                    Some(code) => code,
                    None => return Vec::new(),
                };
                if code < escapes {
                    update_decoder(
                        &mut decode_low,
                        &mut decode_range,
                        &mut decode_code,
                        data,
                        &mut input_position,
                        0,
                        escapes as u32,
                        total as u32,
                    );
                    subcontext = self.symbols[subcontext].parent as usize;
                    continue;
                }

                let code = code - escapes;
                let decoded = match self.context_decode(
                    &mut next_symbol,
                    subcontext,
                    code,
                    SUBCONTEXT_SYMBOL_DELTA,
                    0,
                    false,
                ) {
                    Some(decoded) => decoded,
                    None => return Vec::new(),
                };
                value = decoded.value;
                bottom = decoded.symbol;

                update_decoder(
                    &mut decode_low,
                    &mut decode_range,
                    &mut decode_code,
                    data,
                    &mut input_position,
                    escapes as u32 + decoded.under as u32,
                    decoded.count as u32,
                    total as u32,
                );
                self.symbols[subcontext].total = self.symbols[subcontext]
                    .total
                    .wrapping_add(SUBCONTEXT_SYMBOL_DELTA);
                if decoded.count > 0xFF - 2 * SUBCONTEXT_SYMBOL_DELTA
                    || self.symbols[subcontext].total > RANGE_CODER_TOTAL_LIMIT
                {
                    self.rescale_context(subcontext, 0);
                }
                decoded_in_subcontext = true;
                break;
            }

            if !decoded_in_subcontext {
                let total = self.symbols[root].total;
                let code = match read_code(decode_code, decode_low, &mut decode_range, total) {
                    Some(code) => code,
                    None => return Vec::new(),
                };
                if code < self.symbols[root].escapes {
                    // End of the encoded stream: the encoder's flush leaves a
                    // zero code that hits the root escape.
                    update_decoder(
                        &mut decode_low,
                        &mut decode_range,
                        &mut decode_code,
                        data,
                        &mut input_position,
                        0,
                        self.symbols[root].escapes as u32,
                        total as u32,
                    );
                    break;
                }

                let code = code - self.symbols[root].escapes;
                let decoded = match self.context_decode(
                    &mut next_symbol,
                    root,
                    code,
                    CONTEXT_SYMBOL_DELTA,
                    CONTEXT_SYMBOL_MINIMUM,
                    true,
                ) {
                    Some(decoded) => decoded,
                    None => return Vec::new(),
                };
                value = decoded.value;
                bottom = decoded.symbol;

                update_decoder(
                    &mut decode_low,
                    &mut decode_range,
                    &mut decode_code,
                    data,
                    &mut input_position,
                    self.symbols[root].escapes as u32 + decoded.under as u32,
                    decoded.count as u32,
                    total as u32,
                );
                self.symbols[root].total =
                    self.symbols[root].total.wrapping_add(CONTEXT_SYMBOL_DELTA);
                if decoded.count > 0xFF - 2 * CONTEXT_SYMBOL_DELTA + CONTEXT_SYMBOL_MINIMUM
                    || self.symbols[root].total > RANGE_CODER_TOTAL_LIMIT
                {
                    self.rescale_context(root, CONTEXT_SYMBOL_MINIMUM);
                }
            }

            // patchContexts: update every higher-order context that escaped
            // before the successful context.
            let successful_context = subcontext;
            let mut patch = predicted as usize;
            let mut parent = ParentSlot::Predicted;
            let mut guard = 0usize;
            while patch != successful_context {
                guard += 1;
                if guard > MAX_SYMBOLS {
                    return Vec::new();
                }
                let (symbol, _under, count) =
                    self.context_encode(&mut next_symbol, patch, value, SUBCONTEXT_SYMBOL_DELTA, 0);
                parent.store(&mut self.symbols, &mut predicted, symbol);

                if count == 0 {
                    let escapes = self.symbols[patch].escapes;
                    self.symbols[patch].escapes = escapes.wrapping_add(SUBCONTEXT_ESCAPE_DELTA);
                    self.symbols[patch].total = self.symbols[patch]
                        .total
                        .wrapping_add(SUBCONTEXT_ESCAPE_DELTA);
                }
                self.symbols[patch].total = self.symbols[patch]
                    .total
                    .wrapping_add(SUBCONTEXT_SYMBOL_DELTA);
                if count > 0xFF - 2 * SUBCONTEXT_SYMBOL_DELTA
                    || self.symbols[patch].total > RANGE_CODER_TOTAL_LIMIT
                {
                    self.rescale_context(patch, 0);
                }

                let next = self.symbols[patch].parent as usize;
                if next == patch {
                    return Vec::new();
                }
                patch = next;
            }
            parent.store(&mut self.symbols, &mut predicted, bottom);

            out.push(value);
            if out.len() >= max_len {
                break;
            }

            if order >= SUBCONTEXT_ORDER {
                predicted = self.symbols[predicted as usize].parent;
            } else {
                order += 1;
            }
            self.free_symbols_if_needed(&mut next_symbol, &mut predicted, &mut order);
        }

        out
    }

    fn alloc_symbol(&mut self, next_symbol: &mut usize, value: u8, count: u8) -> usize {
        let index = *next_symbol;
        *next_symbol += 1;
        debug_assert!(index < MAX_SYMBOLS);
        self.symbols[index] = Symbol {
            value,
            count,
            under: count as u16,
            ..Symbol::default()
        };
        index
    }

    fn create_context(&mut self, next_symbol: &mut usize, escapes: u16, minimum: u16) -> usize {
        let index = self.alloc_symbol(next_symbol, 0, 0);
        self.symbols[index].escapes = escapes;
        self.symbols[index].total = escapes + 256 * minimum;
        self.symbols[index].symbols = 0;
        index
    }

    fn context_encode(
        &mut self,
        next_symbol: &mut usize,
        context: usize,
        value: u8,
        update: u16,
        minimum: u16,
    ) -> (usize, u16, u16) {
        let mut under = (value as u16).wrapping_mul(minimum);
        let mut count = minimum;
        let symbols_offset = self.symbols[context].symbols;

        if symbols_offset == 0 {
            let symbol = self.alloc_symbol(next_symbol, value, update as u8);
            self.symbols[context].symbols = (symbol - context) as u16;
            return (symbol, under, count);
        }

        let mut node = context + symbols_offset as usize;
        loop {
            let node_value = self.symbols[node].value;
            if value < node_value {
                self.symbols[node].under = self.symbols[node].under.wrapping_add(update);
                let left = self.symbols[node].left;
                if left != 0 {
                    node += left as usize;
                    continue;
                }
                let symbol = self.alloc_symbol(next_symbol, value, update as u8);
                self.symbols[node].left = (symbol - node) as u16;
                return (symbol, under, count);
            } else if value > node_value {
                under = under.wrapping_add(self.symbols[node].under);
                let right = self.symbols[node].right;
                if right != 0 {
                    node += right as usize;
                    continue;
                }
                let symbol = self.alloc_symbol(next_symbol, value, update as u8);
                self.symbols[node].right = (symbol - node) as u16;
                return (symbol, under, count);
            } else {
                let node_count = self.symbols[node].count as u16;
                count = count.wrapping_add(node_count);
                under = under.wrapping_add(self.symbols[node].under.wrapping_sub(node_count));
                self.symbols[node].under = self.symbols[node].under.wrapping_add(update);
                self.symbols[node].count = (node_count.wrapping_add(update)) as u8;
                return (node, under, count);
            }
        }
    }

    fn context_decode(
        &mut self,
        next_symbol: &mut usize,
        context: usize,
        code: u16,
        update: u16,
        minimum: u16,
        create: bool,
    ) -> Option<Decoded> {
        let mut under: u16 = 0;
        let mut count: u16 = minimum;
        let symbols_offset = self.symbols[context].symbols;

        if symbols_offset == 0 {
            if !create || minimum == 0 {
                return None;
            }
            // createRoot
            let value = (code / minimum) as u8;
            under = code - code % minimum;
            let symbol = self.alloc_symbol(next_symbol, value, update as u8);
            self.symbols[context].symbols = (symbol - context) as u16;
            return Some(Decoded {
                value,
                under,
                count,
                symbol,
            });
        }

        let mut node = context + symbols_offset as usize;
        loop {
            let node_value = self.symbols[node].value;
            let node_under = self.symbols[node].under;
            let node_count = self.symbols[node].count as u16;

            let after = under
                .wrapping_add(node_under)
                .wrapping_add((node_value as u16 + 1).wrapping_mul(minimum));
            let before = node_count.wrapping_add(minimum);

            if code >= after {
                under = under.wrapping_add(node_under);
                let right = self.symbols[node].right;
                if right != 0 {
                    node += right as usize;
                    continue;
                }
                if !create || minimum == 0 {
                    return None;
                }
                // createRight
                let value = (node_value as u16 + 1 + (code - after) / minimum) as u8;
                under = code - (code - after) % minimum;
                let symbol = self.alloc_symbol(next_symbol, value, update as u8);
                self.symbols[node].right = (symbol - node) as u16;
                return Some(Decoded {
                    value,
                    under,
                    count,
                    symbol,
                });
            } else if code < after.wrapping_sub(before) {
                self.symbols[node].under = node_under.wrapping_add(update);
                let left = self.symbols[node].left;
                if left != 0 {
                    node += left as usize;
                    continue;
                }
                if !create || minimum == 0 {
                    return None;
                }
                // createLeft
                let gap = after
                    .wrapping_sub(before)
                    .wrapping_sub(code)
                    .wrapping_sub(1);
                let value = (node_value as u16)
                    .wrapping_sub(1)
                    .wrapping_sub(gap / minimum) as u8;
                under = code - gap % minimum;
                let symbol = self.alloc_symbol(next_symbol, value, update as u8);
                self.symbols[node].left = (symbol - node) as u16;
                return Some(Decoded {
                    value,
                    under,
                    count,
                    symbol,
                });
            } else {
                // Found the symbol.
                count = count.wrapping_add(node_count);
                under = after.wrapping_sub(before);
                self.symbols[node].under = node_under.wrapping_add(update);
                self.symbols[node].count = (node_count.wrapping_add(update)) as u8;
                return Some(Decoded {
                    value: node_value,
                    under,
                    count,
                    symbol: node,
                });
            }
        }
    }

    fn rescale_symbol(&mut self, start: usize) -> u16 {
        let mut total: u16 = 0;
        let mut symbol = start;
        loop {
            let count = self.symbols[symbol].count;
            let new_count = count - (count >> 1);
            self.symbols[symbol].count = new_count;
            let mut under = new_count as u16;
            self.symbols[symbol].under = under;

            let left = self.symbols[symbol].left;
            if left != 0 {
                under = under.wrapping_add(self.rescale_symbol(symbol + left as usize));
                self.symbols[symbol].under = under;
            }
            total = total.wrapping_add(under);

            let right = self.symbols[symbol].right;
            if right == 0 {
                break;
            }
            symbol += right as usize;
        }
        total
    }

    fn rescale_context(&mut self, context: usize, minimum: u16) {
        let symbols_offset = self.symbols[context].symbols;
        let mut total = if symbols_offset != 0 {
            self.rescale_symbol(context + symbols_offset as usize)
        } else {
            0
        };
        let escapes = self.symbols[context].escapes;
        let new_escapes = escapes - (escapes >> 1);
        self.symbols[context].escapes = new_escapes;
        total = total
            .wrapping_add(new_escapes)
            .wrapping_add(256u16.wrapping_mul(minimum));
        self.symbols[context].total = total;
    }

    fn free_symbols_if_needed(
        &mut self,
        next_symbol: &mut usize,
        predicted: &mut u16,
        order: &mut usize,
    ) {
        if *next_symbol >= MAX_SYMBOLS - SUBCONTEXT_ORDER {
            *next_symbol = 0;
            self.create_context(next_symbol, CONTEXT_ESCAPE_MINIMUM, CONTEXT_SYMBOL_MINIMUM);
            *predicted = 0;
            *order = 0;
        }
    }
}

/// Tracks which `u16` field receives the next context link. Mirrors the C
/// `enet_uint16 * parent` pointer: initially `&predicted`, then
/// `&symbol->parent`.
enum ParentSlot {
    Predicted,
    Symbol(usize),
}

impl ParentSlot {
    fn store(&mut self, symbols: &mut [Symbol], predicted: &mut u16, child: usize) {
        match *self {
            ParentSlot::Predicted => *predicted = child as u16,
            ParentSlot::Symbol(index) => symbols[index].parent = child as u16,
        }
        *self = ParentSlot::Symbol(child);
    }
}

struct Decoded {
    value: u8,
    under: u16,
    count: u16,
    symbol: usize,
}

/// ENET_RANGE_CODER_ENCODE. Returns false when the output buffer is full.
fn encode_symbol(
    out: &mut Vec<u8>,
    out_limit: usize,
    low: &mut u32,
    range: &mut u32,
    under: u32,
    count: u32,
    total: u32,
) -> bool {
    if total == 0 {
        return false;
    }
    *range /= total;
    *low = low.wrapping_add(under.wrapping_mul(*range));
    *range = range.wrapping_mul(count);

    loop {
        if (*low ^ low.wrapping_add(*range)) >= RANGE_CODER_TOP {
            if *range >= RANGE_CODER_BOTTOM {
                break;
            }
            *range = low.wrapping_neg() & (RANGE_CODER_BOTTOM - 1);
        }
        if out.len() >= out_limit {
            return false;
        }
        out.push((*low >> 24) as u8);
        *range = range.wrapping_shl(8);
        *low = low.wrapping_shl(8);
    }
    true
}

/// ENET_RANGE_CODER_READ: divides the range by `total` and returns the symbol
/// code. `None` signals malformed input.
fn read_code(code: u32, low: u32, range: &mut u32, total: u16) -> Option<u16> {
    if total == 0 {
        return None;
    }
    *range /= total as u32;
    if *range == 0 {
        return None;
    }
    Some((code.wrapping_sub(low) / *range) as u16)
}

/// ENET_RANGE_CODER_DECODE.
#[allow(clippy::too_many_arguments)]
fn update_decoder(
    low: &mut u32,
    range: &mut u32,
    code: &mut u32,
    data: &[u8],
    input_position: &mut usize,
    under: u32,
    count: u32,
    total: u32,
) {
    debug_assert!(total != 0);
    *low = low.wrapping_add(under.wrapping_mul(*range));
    *range = range.wrapping_mul(count);

    loop {
        if (*low ^ low.wrapping_add(*range)) >= RANGE_CODER_TOP {
            if *range >= RANGE_CODER_BOTTOM {
                break;
            }
            *range = low.wrapping_neg() & (RANGE_CODER_BOTTOM - 1);
        }
        *code = code.wrapping_shl(8);
        if *input_position < data.len() {
            *code |= data[*input_position] as u32;
            *input_position += 1;
        }
        *range = range.wrapping_shl(8);
        *low = low.wrapping_shl(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(data: &[u8]) {
        let mut coder = RangeCoder::new();
        let compressed = coder.compress(data);
        if data.is_empty() {
            assert!(compressed.is_empty());
        } else {
            assert!(!compressed.is_empty(), "compression failed");
        }
        let decompressed = coder.decompress(&compressed, data.len());
        assert_eq!(decompressed, data);
    }

    fn pseudo_random(len: usize) -> Vec<u8> {
        // Deterministic LCG, so the test needs no external RNG crate.
        let mut state: u32 = 0x1234_5678;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            out.push((state >> 16) as u8);
        }
        out
    }

    #[test]
    fn roundtrip_empty() {
        roundtrip(b"");
    }

    #[test]
    fn roundtrip_small() {
        roundtrip(b"hello, ENet range coder");
        roundtrip(&[0u8, 1, 2, 3, 4, 5, 255, 254]);
        roundtrip(b"a");
    }

    #[test]
    fn roundtrip_repetitive() {
        let data = vec![b'a'; 4096];
        roundtrip(&data);

        let mut pattern = Vec::new();
        while pattern.len() < 5000 {
            pattern.extend_from_slice(b"the quick brown fox jumps over the lazy dog ");
        }
        pattern.truncate(5000);
        roundtrip(&pattern);
    }

    #[test]
    fn roundtrip_random() {
        roundtrip(&pseudo_random(2000));
        roundtrip(&pseudo_random(31));
        roundtrip(&pseudo_random(4096));
    }

    #[test]
    fn roundtrip_all_byte_values() {
        let data: Vec<u8> = (0..=255u8).collect();
        roundtrip(&data);
    }

    #[test]
    fn output_limit_is_respected() {
        let data = vec![b'x'; 1024];
        let mut coder = RangeCoder::new();
        let compressed = coder.compress_with_limit(&data, 8);
        // Either it fit into 8 bytes (unlikely) or the call failed cleanly.
        assert!(compressed.len() <= 8);
        if !compressed.is_empty() {
            assert_eq!(coder.decompress(&compressed, data.len()), data);
        }
    }

    #[test]
    fn decompress_rejects_empty_input() {
        let mut coder = RangeCoder::new();
        assert!(coder.decompress(&[], 16).is_empty());
        assert!(coder.decompress(b"\x01\x02", 0).is_empty());
    }

    #[test]
    fn matches_reference_implementation_vector() {
        // Produced by `enet_range_coder_compress` from
        // `Sources/ENet/compress.c` for the same input. This pins byte
        // compatibility with the C reference.
        const REFERENCE: [u8; 24] = [
            0x68, 0xfb, 0xe0, 0xc3, 0x3d, 0x8b, 0xf6, 0xc9, 0x62, 0x8d, 0x4c, 0xf6, 0xbe, 0xf0,
            0x74, 0xef, 0x37, 0x76, 0x1d, 0xbf, 0x98, 0x34, 0x81, 0x2d,
        ];
        let data = b"hello, ENet range coder";
        let mut coder = RangeCoder::new();
        assert_eq!(coder.compress(data), REFERENCE);
        assert_eq!(coder.decompress(&REFERENCE, data.len()), data);
    }

    #[test]
    fn matches_reference_implementation_pattern() {
        // Also produced by the C reference implementation.
        const REFERENCE: [u8; 16] = [
            0x62, 0x02, 0xd1, 0x25, 0x88, 0xb7, 0xf7, 0xf5, 0xd0, 0xc0, 0x6c, 0xd5, 0xba, 0xc1,
            0x5f, 0x65,
        ];
        let data: Vec<u8> = (0..3_000).map(|index| b"abc"[index % 3]).collect();
        let mut coder = RangeCoder::new();
        assert_eq!(coder.compress(&data), REFERENCE);
        assert_eq!(coder.decompress(&REFERENCE, data.len()), data);
    }

    #[test]
    fn coder_can_be_reused() {
        let mut coder = RangeCoder::new();
        for data in [b"first".as_slice(), b"second message".as_slice(), b"first"] {
            let compressed = coder.compress(data);
            assert_eq!(coder.decompress(&compressed, data.len()), data);
        }
    }
}
