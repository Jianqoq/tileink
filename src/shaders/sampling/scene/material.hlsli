void evaluate_material(uint2 p){
    uint2 size=settings.region.xy;
    float4 values[16];
    [unroll]for(uint j=0;j<16;j++)values[j]=0;
    float4 pos=visibility.Load(int3(p+uint2(0,3*size.y),0));
    uint slot=uint(visibility.Load(int3(p+uint2(0,size.y),0)).x);
    uint row=objects.Load(88+80*slot);
    bool work=pos.w>0 && row<TI_RAW(0).y;
#ifdef DEMAND
    work=work && demand.Load(int3(p,0)).x>0;
#endif
    [branch] if(work){
        ti_evaluate(p,slot,row,pos,values);
    }
#ifdef CORE_ONLY
    dst[p]=values[0];
    dst[p+uint2(size.x,0)]=values[1];
    dst[p+uint2(0,size.y)]=values[12];
    dst[p+size]=values[14];
#else
    [unroll]for(uint k=0;k<16;k++)dst[p+uint2(k%4,k/4)*size]=values[k];
#endif
}
