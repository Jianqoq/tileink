if(p.x>=100u)return;
    uint k=p.x+(p.y%4u)*100u;
    uint probe=p.y/4u;
    float4 value=float4(0,0,0,0);
    if(k<384u){
        float4 tap=FETCH(incident,k,probe);
        value=float4(tap.rgb,step(0.0f,tap.a));
    }else if(k<396u){
        float3 axis=probe_axis((k-384u)%6u);
        float total=0.0f;
        for(uint i=0u;i<384u;i++){
            float3 r=probe_direction(i);
            float l2=dot(r,r);
            float w=max(dot(axis,r),0.0f)/(l2*l2);
            // Irradiance integrates a cosine hemisphere. Visibility needs
            // directional distance moments: weight by cos^13 to keep rays
            // grazing past a wall from diluting its forward depth.
            if(k>=390u){
                float c=max(dot(axis,r),0.0f);
                float c2=c*c/l2;
                float c4=c2*c2;
                w*=c4*c4*c4;
            }
            float4 tap=FETCH(incident,i,probe);
            float t=tap.w<0.0f?1.0f:tap.w;
            value+=w*(k<390u?float4(tap.rgb,step(0.0f,tap.a)):float4(t,t*t,step(0.0f,tap.a),1));
            total+=w;
        }
        value/=total;
        value.a=saturate(value.a);
    }
    STORE(p,value);
