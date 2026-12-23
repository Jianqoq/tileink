[numthreads(8,8,1)]
void jacobi(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    float4 q=pressure[i];
    if(q.w==0){dst[i]=0;return;}
    int2 c=column(i), x=int2(1,0), y=x.yx;
    int k=layer(i);
    float adjacent=phi(i,c+x,k)+phi(i,c-x,k)+phi(i,c+y,k)+phi(i,c-y,k)
                 +phi(i,c,k-1)+phi(i,c,k+1);
    dst[i]=float4((adjacent-q.y)/6.,q.y,0,1);
}
