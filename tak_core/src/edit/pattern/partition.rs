// Adapted from NumPy 1.26.4 selection.cpp for finite squared distances and
// one partition index. Equal-distance examples can have different residuals
// or joint poses, so the order of ties at the shortlist boundary matters.
// https://github.com/numpy/numpy/blob/v1.26.4/numpy/core/src/npysort/selection.cpp
//
// Copyright (c) 2005-2023, NumPy Developers.
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are
// met:
//
//     * Redistributions of source code must retain the above copyright
//        notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above
//        copyright notice, this list of conditions and the following
//        disclaimer in the documentation and/or other materials provided
//        with the distribution.
//
//     * Neither the name of the NumPy Developers nor the names of any
//        contributors may be used to endorse or promote products derived
//        from this software without specific prior written permission.
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
// "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
// LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
// A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
// OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
// LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
// DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
// THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

pub(super) fn nth(values: &[f64], indices: &mut [usize], nth_index: usize) {
    if nth_index < 3 {
        for slot in 0..=nth_index {
            let mut minimum = slot;
            for next in slot + 1..indices.len() {
                if values[indices[next]] < values[indices[minimum]] {
                    minimum = next;
                }
            }
            indices.swap(slot, minimum);
        }
        return;
    }
    if nth_index == indices.len() - 1 {
        let mut maximum = 0;
        for next in 1..indices.len() {
            if values[indices[next]] >= values[indices[maximum]] {
                maximum = next;
            }
        }
        indices.swap(nth_index, maximum);
        return;
    }

    let mut budget = 2 * indices.len().ilog2();
    let (mut start, mut stop) = (0, indices.len() - 1);
    while start + 1 < stop {
        // The median-of-three leaves sentinels for both scans.
        let (mut left, mut right) = (start + 1, stop);
        if budget > 0 || right - left < 5 {
            let mid = start + (stop - start) / 2;
            swap_less(values, indices, stop, mid);
            swap_less(values, indices, stop, start);
            swap_less(values, indices, start, mid);
            indices.swap(mid, start + 1);
        } else {
            let pivot = left + median_of_fives(values, &mut indices[left..right]);
            indices.swap(start, pivot);
            left -= 1;
            right += 1;
        }
        budget = budget.saturating_sub(1);
        let pivot = values[indices[start]];
        loop {
            left += 1;
            while values[indices[left]] < pivot {
                left += 1;
            }
            right -= 1;
            while pivot < values[indices[right]] {
                right -= 1;
            }
            if right < left {
                break;
            }
            indices.swap(left, right);
        }
        indices.swap(start, right);
        if right >= nth_index {
            stop = right - 1;
        }
        if right <= nth_index {
            start = left;
        }
    }
    if stop == start + 1 {
        swap_less(values, indices, stop, start);
    }
}

fn swap_less(values: &[f64], indices: &mut [usize], a: usize, b: usize) {
    if values[indices[a]] < values[indices[b]] {
        indices.swap(a, b);
    }
}

fn median_of_fives(values: &[f64], indices: &mut [usize]) -> usize {
    let groups = indices.len() / 5;
    for group in 0..groups {
        let start = group * 5;
        let five = &mut indices[start..start + 5];
        for (a, b) in [(1, 0), (4, 3), (3, 0), (4, 1), (2, 1)] {
            swap_less(values, five, a, b);
        }
        let slot = if values[five[3]] < values[five[1]] {
            1
        } else if values[five[3]] < values[five[2]] {
            3
        } else {
            2
        };
        indices.swap(start + slot, group);
    }
    if groups > 2 {
        nth(values, &mut indices[..groups], groups / 2);
    }
    groups / 2
}
