// Bijective on the power-of-two block. Odd multiplication alone leaves
// the first Sobol bit locked to the same parity across every domain.
uint ti_domain_index(uint i,uint key,uint bits){
    uint mask=(1u<<bits)-1u;
    uint n=(i*(key|1u)+ti_pcg(key))&mask;
    n^=n>>max(1u,bits/2u);
    n=(n*(ti_pcg(key^0xc79b30u)|1u))&mask;
    return n^(n>>max(1u,(bits+2u)/3u));
}
