// Direction numbers for x^2+x+1, initialized with 1 and 3.
TI_CST uint TI_SOBOL_Z[32]={
    0x80000000u,0xc0000000u,0x60000000u,0x90000000u,
    0xe8000000u,0x5c000000u,0x8e000000u,0xc5000000u,
    0x68800000u,0x9cc00000u,0xee600000u,0x55900000u,
    0x80680000u,0xc09c0000u,0x60ee0000u,0x90550000u,
    0xe8808000u,0x5cc0c000u,0x8e606000u,0xc5909000u,
    0x6868e800u,0x9c9c5c00u,0xeeee8e00u,0x5555c500u,
    0x8000e880u,0xc0005cc0u,0x60008e60u,0x9000c590u,
    0xe8006868u,0x5c009c9cu,0x8e00eeeeu,0xc5005555u
};
uint ti_sobol_z(uint n){
    uint word=0u;
    while(n!=0u){
        word^=TI_SOBOL_Z[TI_FIRST(n)];
        n&=n-1u;
    }
    return word;
}
