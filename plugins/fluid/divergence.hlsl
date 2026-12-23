float neighbor(int2 i,int2 c,int l,int axis) {
    if(l<0) return forced(i)[axis];
    int2 j=at(c,l);
    if(j.x<0) return -forced(i)[axis];
    if(!live(j)) return -forced(i)[axis];
    return forced(j)[axis];
}
[numthreads(8,8,1)]
void divergence(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    int2 c=column(i), x=int2(1,0), y=x.yx;
    int k=layer(i);
    float div=neighbor(i,c+x,k,0)-neighbor(i,c-x,k,0)
              +neighbor(i,c+y,k,1)-neighbor(i,c-y,k,1)
              +neighbor(i,c,k-1,2)-neighbor(i,c,k+1,2);
    dst[i]=float4(0,div*.5,0,1);
}
