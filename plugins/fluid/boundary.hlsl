float phi(int2 i,int2 c,int k) {
    if(k<0) return 0;
    int2 j=at(c,k);
    if(j.x<0) return pressure[i].x;
    float4 v=pressure[j];
    return v.w>0 ? v.x : pressure[i].x;
}
