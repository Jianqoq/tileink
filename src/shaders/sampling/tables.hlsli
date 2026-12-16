// Exclusive-boundary bilinear integral in normalized coordinates.
float ti_corner(TI_IMAGE sat,uint2 p){
    if(any(p==uint2(0,0)))return 0.0f;
    return TI_LOAD(sat,p-1u).y;
}
float ti_integral(TI_IMAGE sat,uint2 size,float2 uv){
    float2 pos=uv*float2(size);
    uint2 a=min(uint2(pos),size-1u);
    float2 t=pos-float2(a);
    float2 row=float2(1.0f-t.x,t.x);
    float lo=dot(row,float2(ti_corner(sat,a),ti_corner(sat,a+uint2(1,0))));
    float hi=dot(row,float2(ti_corner(sat,a+uint2(0,1)),ti_corner(sat,a+1u)));
    return lo*(1.0f-t.y)+hi*t.y;
}
float ti_rect(TI_IMAGE sat,uint2 size,float4 box){
    return ti_integral(sat,size,box.zw)+ti_integral(sat,size,box.xy)
         -ti_integral(sat,size,box.xw)-ti_integral(sat,size,box.zy);
}
