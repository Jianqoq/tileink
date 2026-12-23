// APIC particle -> grid, tensor quadratic B-spline kernel.
// Affine rows represent dv / d(cell coordinate).
float weight(float d) {
    d=abs(d);
    return d < .5 ? .75-d*d : .5*pow(max(0.,1.5-d),2.);
}
