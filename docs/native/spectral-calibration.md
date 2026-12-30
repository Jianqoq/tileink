# Dispersion from an Abbe number

A three-closure RGB material specifies three refractive indices. A physical material instead specifies an index at the Fraunhofer d line and an Abbe number. The two descriptions are distinct. The Blender Principled scale multiplies the reciprocal Abbe number. A zero scale or zero Abbe number disables the effect. A constant link and an unlinked socket carry the same value. Spatially varying linked controls remain unsupported.

## Derivation

[OpenPBR and Cycles, D100](research-credits.md) use the Cauchy relationship. Let the wavelengths d, C and F be 587.6, 656.3 and 486.1 nm respectively. Define
`q(l) = (1/l² − 1/d²) / (1/F² − 1/C²)`. The corresponding index is
`n(l) = n_d + q(l) (n_d − 1) / V_d`.

For each integer wavelength from 360 through 830 nm, multiply the standard observer's XYZ response by the D65 illuminant. Transform to linear sRGB using the inverse primary matrix. Each column of the primary matrix is a primary chromaticity in XYZ scaled so that all three columns sum to unit-luminance D65 white. The primaries are (0.64, 0.33), (0.30, 0.60), (0.15, 0.06) and white is (0.3127, 0.3290). The colorimetric convention is also documented by the W3C CSS Working Group in [CSS Color Module Level 4](https://www.w3.org/TR/css-color-4/#color-conversion-code). No implementation code is reused.

Call the resulting signed response in one channel `r(l)`. Compute `sum(q(l) r(l)) / sum(r(l))` separately per channel. Keep the signed tails. Clamping them would change the effective observer. Our measured moments in RGB order, rounded to six decimals, are −0.277926, 0.247898 and 1.149319. They describe the first-order change in linear response to refractive index under daylight. No scene, image, mesh, pixel coordinates, renderer output or correction by comparison with Cycles enters this calculation.

This reduces the number of directions to three. A single direction per band cannot reconstruct the finite width of a spectral line or a discontinuity at a critical angle. Cycles samples actual wavelengths and uses a D65-weighted contribution. See also [Peters on spectral and RGB rendering](https://momentsingraphics.de/SpectralRendering3Results.html). The Tileink implementation retains RGB throughput. It does not claim a spectral solver.

## Calibration data and attribution

Both source tables were read locally and verified against the published checksums. The original CSV files do not ship with Tileink. The CIE data and the derived observer table are available under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The derived data are marked in their own Rust module. The integration and rendering code is independently written.

* International Commission on Illumination (CIE), Vienna, 2019. [Colour-matching functions of CIE 1931 standard colorimetric observer](https://doi.org/10.25039/CIE.DS.xvudnb9b), 2° observer, 1 nm. [Table and metadata](https://cie.co.at/datatable/cie-1931-colour-matching-functions-2-degree-observer). MD5 `17cca777db64b17170f06f67ce9d3ab7`.
* International Commission on Illumination (CIE), Vienna, 2019. [CIE standard illuminant D65](https://doi.org/10.25039/CIE.DS.hjfjmt59), 1 nm. [Table and metadata](https://cie.co.at/datatable/cie-standard-illuminant-d65). MD5 `03d4eb9b837c60671627c946fb534deb`.

## Continuous wavelength sampling for light-side caustics

H44 uses the same Cauchy formula and a D65-weighted observer for closed, smooth transmission paths in the hybrid light-side caustic pass. The observer table samples the 1 nm source tables every 5 nm over 360–830 nm. Transform to signed linear sRGB, multiply by the interval width and normalize each channel by its trapezoidal integral. This yields unit white upon integration. Each interval has probability mass equal to 99% of the normalized trapezoidal integral of the RGB L1 magnitude within that interval plus 1% uniform mass over all intervals. The shader inverts the resulting CDF. Within an interval it interpolates the wavelength and response and divides the response by the interval's probability mass.

Each initial light sample draws one independent uniform variate in each of three CDF strata. The shader traces each wavelength through the interfaces and adds one third of its weighted response at the receiver. It retains negative linear RGB components in the photon accumulator. RGB throughput still represents numerically authored lights and media. Paths containing an explicit RGB offset retain three-band evaluation. The derived data and an extra GPU binding payload are needed only in caustic passes with a participating Abbe material. See [H44](research-credits.md) for the original sources and [the comparison](experiments/hybrid-spectral-caustics.md) for local measurements.

[H45](experiments/hybrid-caustic-tir.md) keeps the same wavelength through total internal reflection. The refractive indices for that wavelength determine whether an interface reflects the entire incident beam.
