# Device filters

Device graphs and marker Smooth share Butterworth coefficients and one end rule. Cell layout → [GRAPH cells](device-grid.md).

## Muscle color

Use raw valid slots on the device clock. A change to GRAPH, including bypass, has no effect on Anatomy. Preserve missing sample rows as a mask. The fixed color pipeline fills those slots only in filter scratch, then restores gaps.
Use third-order forward/backward Butterworth high-pass at 35 Hz, demean, absolute value, then third-order forward/backward low-pass at 25 Hz. Pad the file with one second of zeros per side, capped at max(10, floor(sample count / 4)). Use 12 samples of odd reflection per stage. Crop, floor at zero, then average by motion frame.
Take a centred 100 ms mean weighted by overlap with each frame. Stop at missing frames and renormalize within that run. Choose the largest eligible mean across this file alone. Exclude centres affected by file boundaries, gaps or a sample supplying more than half the local squared deviation from the median. Use the low-pass impulse's first zero crossing for the spike radius and 99.9% of the combined absolute two-way impulse mass for exclusion (21 and 86 ms respectively at 1,000 Hz).
Keep missing values and ratios over one. Zero means no signal. A clean silent trace stays zero. No eligible maximum gives an unavailable reason.

## Chain and input

- Edit in the box behind `Filter` or the badge: GRAPH list group (all force plates / EMG) or a hovered device cell name. Badge names the finished chain. Devices of one group or of one [combined cell](device-grid.md#combined-force-plates-and-center-of-pressure) with different chains → `Mixed`; box picks the device. Esc or × closes the box.
- One ordered chain per file/device; all channels, grid cells, views/tabs and floating plate graph share it. Initial empty/bypassed, Show raw enabled. Repeat/reorder/remove stages freely; committed edits calculate immediately without Apply. Display only: no file values, dirty state, saves or undo history changed; chains never persist in app.ron.
- Stages: Demean, Low-pass, High-pass, Band-pass, Band-stop, Rectify, Moving RMS. Invalid fields retain last valid output with short English reason; pending computation retains previous curves. Visible explanation: `Display only · file values unchanged`.
- Orchestrator choice, unconfirmed defaults on stage creation only: LP6 Hz, HP20 Hz, BP20–450 Hz, BS59–61 Hz, order4, Zero-lag enabled, RMS50 ms. Start below Nyquist by clamping new defaults; entered values never silently corrected.
- Plate input = recorded frame means at FrameRate. Other analog = every valid sample at samples/frame×FrameRate. Structural proof of sample count required for high-frequency processing; never guess EMG physiology from device names. 3D floor colors remain raw.
- Nonplate output reduced to per-frame mean plus pale min/max envelope. Signed raw input also retains within-frame extrema; mean cancellation must not erase amplitude. Raw overlay behind processed curve, same color at lower opacity.

## Numeric definition

- Pure Rust f64 Butterworth, order1–8, bilinear transform/prewarp, SOS cascade. LP/HP design N; BP concatenates HP(low)→LP(high); BS transforms lowpass prototype, digital order2N. Core also offers IIR notch(f0,Q). Input Hz is design cutoff, no forward/backward frequency correction.
- Zero-lag splits finite runs and filters each forward/backward inside its endless odd continuation → [Ends of a run](#ends-of-a-run). Disabled Zero-lag = zero-state causal single pass, no continuation.
- References: [sosfiltfilt](https://docs.scipy.org/doc/scipy/reference/generated/scipy.signal.sosfiltfilt.html), [iirnotch](https://docs.scipy.org/doc/scipy/reference/generated/scipy.signal.iirnotch.html). `sosfiltfilt` default padlen = short copy, not this rule. Required error ≤1e-9 of the input range against scipy with the endless copy. Below about 0.1 Hz at 2,000 Hz f64 coefficients themselves limit accuracy: about 1e-8 at 0.01 Hz.
- Demean subtracts finite full-record mean; Rectify takes absolute value. RMS window=round(fs×ms/1000), minimum1; centered, even length includes one extra left neighbor. Edge divisor = actual sample count within same finite run.
- NaN/Inf separate runs. Never join across gaps. Every Zero-lag filter works from three consecutive values, at every order. With any Zero-lag stage, keep runs of one or two values raw for the whole chain and count each skipped run once. Chains without Zero-lag keep processing all finite runs. Require 0<cutoff<fs/2, low<high, 1≤N≤8.

### Ends of a run

- One rule for graphs and marker Smooth: before the first sample x₀ stands 2x₀−xⱼ, behind the last the same around it, again and again. No padding length to choose.
- Same thing as line through both end samples + rest that is 0 there and repeats every 2(n−1) samples. LP/BS/notch pass the line and keep both end samples exactly. HP/BP remove it: first and last sample exactly 0.
- Solution: run longer than filter memory → literal copy as long as the memory (slowest pole faded by e⁻⁴⁰). Shorter run → steady state of one period, exact for every cutoff.
- Continue once per chain, at the first Zero-lag stage. Later stages work on the continued curve. Never turn again after Rectify/RMS: BP ends at 0, a second turn would hold every EMG envelope at 0.
- Rectify, Moving RMS or one-way stage behind the first Zero-lag stage: changed continuation goes along as far as later stages feel it, at most 4,194,304 samples per side (order4: cutoffs below about 0.008 Hz at 2,000 Hz). One-way stage starts from rest at the first recorded sample.
- Demean mean = recorded samples only, raw short runs included, continuation never.
- Marker Smooth = first-order LP of this rule, own solution `lowpass_full_mirror`: saved coordinates keep every bit. Skips runs shorter than three frames. Unit test holds both solutions together.

## Workers and validity

Result key = file/device/raw generation/chain. Accept current results only; a completed plate is not recomputed when other analog arrives. Keep four completed chains/device, retire oldest large buffers off-thread. Reading prepares full samples/rates; filtering and disposal stay on workers. Hidden tabs start no fresh reads. Product never starts local Python for processing.

## Steady controls

- Computing occupies fixed-width header-right slot; blank when idle. Each stage reserves one error line; worker error and short-run count each reserve fixed footer line. Values/status never shift existing rows. Invalid field stays red; last valid output retained.
- Numeric values/order use typed text boxes. Enter/blur commits; Esc restores prior value. Invalid text stays visible/red until corrected; no drag-to-change. Other chain behavior unchanged.
