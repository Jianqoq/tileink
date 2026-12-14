float rand01(uint n){
    n^=n>>16; n*=0x7feb352du; n^=n>>15; n*=0x846ca68bu; n^=n>>16;
    return float(n>>8)*(1.0f/16777216.0f);
}
float curve4(float4 keys,float t){
    float u=clamp(t*3.0f,0.0f,3.0f);
    int k=min(2,int(u));
    return MIX(keys[k],keys[k+1],u-float(k));
}
