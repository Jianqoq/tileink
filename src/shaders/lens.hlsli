// Decode the same motion table and optional deformation delta as TAA.
// The shutter spans a fraction of the unjittered frame-to-frame displacement.
float2 velocity(int2 p,Params cfg,IMAGE depth,IMAGE ids,MOTION_TABLE table,IMAGE warp){
    float4 key=FETCH(ids,p);
    float4 z=FETCH(depth,p);
    if(key.a==0.0f||z.a==0.0f)return float2(0,0);
    uint slot=object_slot(key);
    if(PREVIOUS_SLOT(table,slot)==0)return float2(0,0);
    float2 size=cfg.extent.xy;
    float2 here=float2(p)+0.5f-cfg.extent.zw;
    float4 delta=cfg.energy.w>0.0f?FETCH(warp,p):float4(0,0,0,0);
    float4 h=previous_clip(here,size,decode_depth(z),cfg.extent.zw,delta,table,slot);
    if(h.w<=0.0f||h.z<0.0f||h.z>h.w)return float2(0,0);
    float2 v=((h.xy/h.w*float2(0.5f,-0.5f)+0.5f)*size-here)*cfg.lens.z;
    return v*min(1.0f,32.0f/max(0.001f,length(v)));
}
// Separable Gaussian above display white. Accumulate HDR contribution
// and optical coverage separately so bloom can spill onto a clear target.
float weight_at(int i){return exp(-float(i*i)/32.0f);}
float4 highlight(int2 p,Params cfg,IMAGE img){
    float4 sum=float4(0,0,0,0);
    float total=0.0f;
    for(int x=-10;x<=10;x++){
        int2 q=p+int2(x,0);
        float w=weight_at(x);
        total+=w;
        if(outside(q,cfg))continue;
        float4 c=FETCH(img,q);
        float energy=max(c.r,max(c.g,c.b))*cfg.eye.w;
        sum+=c*(w*saturate((energy-c.a)/max(energy,0.0001f)));
    }
    return sum/total;
}
float4 lens(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE glow,float2 motion){
    float4 center=FETCH(img,p);
    float4 z=FETCH(depth,p);
    float d=z.a>0.0f?view_depth(p,cfg,z):0.0f;
    float radius=d>0.0f?min(32.0f,cfg.lens.x*abs(1.0f-cfg.lens.y/d)):0.0f;
    float speed=length(motion);
    float4 sum=center;
    float total=1.0f;
    if(radius>0.5f||speed>0.5f){
        for(int i=1;i<=24;i++){
            float t=(float(i)-0.5f)/24.0f;
            float a=float(i)*2.39996323f;
            float2 disk=radius*sqrt(t)*float2(cos(a),sin(a));
            int2 q=p+int2(round(disk+motion*(t-0.5f)));
            if(outside(q,cfg))continue;
            float4 other=FETCH(depth,q);
            float w=1.0f;
            // Do not gather a nearer in-focus silhouette into a blurred background.
            if(other.a>0.0f&&radius>0.5f){
                float near_d=view_depth(q,cfg,other);
                if(near_d<0.98f*d){
                    float near_radius=cfg.lens.x*abs(1.0f-cfg.lens.y/near_d);
                    w=saturate(near_radius-length(disk)+0.5f);
                }
            }
            sum+=w*FETCH(img,q);
            total+=w;
        }
    }
    float4 c=sum/total;
    if(cfg.strength.z>0.0f){
        float4 bleed=float4(0,0,0,0);
        float norm=0.0f;
        for(int y=-10;y<=10;y++){
            int2 q=p+int2(0,y);
            float w=weight_at(y);
            norm+=w;
            if(!outside(q,cfg))bleed+=w*FETCH(glow,q);
        }
        bleed*=cfg.strength.z/norm;
        c.rgb+=bleed.rgb;
        c.a+=saturate(bleed.a)*(1.0f-c.a);
    }
    return layer_display(c,cfg.lens.w>0.0f,cfg.eye.w);
}
