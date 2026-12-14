// Shared HLSL and Metal implementation. Resources use backend-native
// declarations. All radiometric operations below happen in linear RGB.
struct LightingParams {
    float4x4 inverse_camera;
    float4x4 shadow;
    float4 eye_exposure;
    float4 direction_bias;
    float4 intensity;
    uint4 extent;
};

#define PI_F 3.14159265359f
float3 decode_srgb(float3 c) {
    float3 nonlinear = pow((c + 0.055f) / 1.055f, float3(2.4f,2.4f,2.4f));
    return BLEND(c / 12.92f, nonlinear, step(float3(0.04045f,0.04045f,0.04045f), c));
}

float4 display_color(float4 hdr, float exposure) {
    // ACES filmic fit, followed by the sRGB transfer curve. Clamp the
    // input above the white point before the quadratic to avoid overflow.
    float3 x = min(hdr.rgb * exposure, 64.0f);
    float3 c = saturate((x*(2.51f*x+0.03f))/(x*(2.43f*x+0.59f)+0.14f));
    float3 nonlinear = 1.055f * pow(c, float3(1,1,1)/2.4f) - 0.055f;
    float3 rgb = BLEND(12.92f*c, nonlinear, step(float3(1,1,1)*0.0031308f,c));
    return float4(rgb*hdr.a,hdr.a);
}

float unpack_depth(float4 packed_z) {
    return dot(round(packed_z.rgb*255.0f),float3(1,256,65536)) / 16777215.0f;
}

float3 unpack_normal(float2 enc) {
    float2 oct = enc*2.0f-1.0f;
    float3 n = float3(oct,1.0f-abs(oct.x)-abs(oct.y));
    float t = saturate(-n.z);
    n.xy += float2(n.x<0?t:-t,n.y<0?t:-t);
    return normalize(n);
}

// Sample across the longitude seam, clamp at the poles and interpolate
// decoded texels. Filtering encoded colors would darken the horizon.
float3 environment(SAMPLE_IMAGE sky, float3 d) {
    int2 size = int2(dimensions(sky));
    // A constant environment has no seam, filtering or angular dependence.
    if (all(size==int2(1,1))) return decode_srgb(READ(sky,int2(0,0)).rgb);
    float longitude = abs(d.x)+abs(d.z)>1e-7f ? atan2(d.z,d.x) : 0.0f;
    float2 uv = float2(longitude*(0.5f/PI_F)+0.5f,acos(clamp(d.y,-1.0f,1.0f))/PI_F);
    float2 p = uv * float2(size)-0.5f;
    int2 lo = int2(floor(p));
    int x0=(lo.x + size.x)%size.x, x1=(x0+1)%size.x;
    int y0=max(lo.y,0), y1=min(lo.y+1,size.y-1);
    float2 f=p-floor(p);
    float3 a=decode_srgb(READ(sky,int2(x0,y0)).rgb);
    float3 b=decode_srgb(READ(sky,int2(x1,y0)).rgb);
    float3 c=decode_srgb(READ(sky,int2(x0,y1)).rgb);
    float3 e=decode_srgb(READ(sky,int2(x1,y1)).rgb);
    return BLEND(BLEND(a,b,f.x),BLEND(c,e,f.x),f.y);
}

float visibility_region(SAMPLE_IMAGE depth, LightingParams frame, float3 world, float nl, int2 origin, float footprint) {
    float bias = frame.direction_bias.w;
    if (bias<0.0f) return 1.0f;
    float3 q=TRANSFORM(frame.shadow,float4(world,1)).xyz;
    if (any(abs(q.xy)>1.0f) || q.z<0.0f || q.z>1.0f) return 1.0f;
    int2 size=int2(frame.extent.xy);
    int2 center=int2((q.xy*float2(0.5f,-0.5f)+0.5f)*float2(size));
    float receiver=q.z-bias*footprint;
    // Bound the receiver-plane depth change across the 3x3 PCF footprint.
    receiver -= footprint * 1.5f * sqrt(saturate(1.0f-nl*nl)) / (max(nl,0.1f)*float(min(size.x,size.y)));
    float lit=0.0f;
    for (int y=-1;y<=1;y++) for(int x=-1;x<=1;x++) {
        int2 p=center+int2(x,y);
        if (any(p<0) || any(p>=size)) { lit+=1.0f; continue; }
        float4 sample_z=READ(depth,origin+p);
        if (sample_z.a==0.0f || receiver<=unpack_depth(sample_z)) lit+=1.0f;
    }
    return lit/9.0f;
}

float visibility(SAMPLE_IMAGE depth, LightingParams frame, float3 world, float nl) {
    return visibility_region(depth,frame,world,nl,int2(0,0),1.0f);
}

float3 fresnel(float3 f0,float vh) {
    float x=1.0f-saturate(vh);
    return f0+(1.0f-f0)*(x*x*x*x*x);
}

// Height-correlated Smith masking divided by 4 (N.V)(N.L).
float smith(float nv,float nl,float a2) {
    float lv=nl*sqrt(nv*nv*(1.0f-a2)+a2);
    float ll=nv*sqrt(nl*nl*(1.0f-a2)+a2);
    return 0.5f/max(lv+ll,1e-7f);
}

float3 direct_light(float3 base,float3 f0,float3 n,float3 v,float3 l,float nv,float nl,float a2) {
    float3 h=normalize(v+l);
    float nh=saturate(dot(n,h));
    float den=nh*nh*(a2-1.0f)+1.0f;
    float distribution=a2/(PI_F*den*den);
    float3 f=fresnel(f0,dot(v,h));
    return nl*(base*(1.0f-f)/PI_F+f*distribution*smith(nv,nl,a2));
}

// Deterministic Hammersley integration of cosine-weighted diffuse and GGX
// half-vector lobes. The specular PDF cancels D and the 4 V.H Jacobian.
float3 indirect_light(SAMPLE_IMAGE sky, float3 base,float3 f0,float3 n,float3 v,
                      float nv,float a2,uint samples) {
    float3 axis=abs(n.y)<0.999f?float3(0,1,0):float3(1,0,0);
    float3 t=normalize(cross(axis,n)), b=cross(n,t);
    float3 result=float3(0,0,0);
    for (uint i=0;i<samples;i++) {
        float xi=(float(i)+0.5f)/float(samples);
        float phi=2.0f*PI_F*float(REVERSE_BITS(i))*2.32830643654e-10f;
        float3 ring=t*cos(phi)+b*sin(phi);
        float3 d=n*sqrt(1.0f-xi)+ring*sqrt(xi);
        result+=base*(1.0f-fresnel(f0,dot(v,normalize(v+d))))*environment(sky,d);
        float nh=sqrt((1.0f-xi)/(1.0f+(a2-1.0f)*xi));
        float3 h=n*nh+ring*sqrt(saturate(1.0f-nh*nh));
        float vh=dot(v,h);
        float3 l=2.0f*vh*h-v;
        float nl=dot(n,l);
        if (vh>0 && nl>0) {
            float w=4.0f*nl*vh*smith(nv,nl,a2)/nh;
            result+=environment(sky,l)*fresnel(f0,vh)*w;
        }
    }
    return result/float(samples);
}

float4 shade(uint2 p,LightingParams frame,SAMPLE_IMAGE albedo,SAMPLE_IMAGE material,
             SAMPLE_IMAGE depth,SAMPLE_IMAGE shadow_map,SAMPLE_IMAGE sky) {
    float4 z=READ(depth,p);
    if(z.a==0) return float4(0,0,0,0);
    float2 uv=(float2(p)+0.5f)/float2(frame.extent.xy);
    float4 clip=float4(uv*float2(2,-2)+float2(-1,1),unpack_depth(z),1);
    float4 projected=TRANSFORM(frame.inverse_camera,clip);
    float3 world=projected.xyz/projected.w;
    float3 v=normalize(frame.eye_exposure.xyz-world);
    float4 surface=READ(material,p);
    float3 n=unpack_normal(surface.xy);
    if (frame.extent.w==1) return READ(albedo,p);
    if (frame.extent.w==2) return float4(n*0.5f+0.5f,1);
    if (frame.extent.w==3) return float4(surface.zzz,1);
    if (frame.extent.w==4) return float4(surface.www,1);
    if (frame.extent.w==5) return float4(clip.zzz,1);
    if(dot(n,v)<0) n=-n;
    float nv=max(dot(n,v),1e-4f);
    float roughness=max(0.045f,surface.z);
    float a2=roughness*roughness*roughness*roughness;
    float3 color=decode_srgb(READ(albedo,p).rgb);
    float3 f0=BLEND(float3(0.04f,0.04f,0.04f),color,surface.w);
    float3 base=color*(1.0f-surface.w);
    float3 l=frame.direction_bias.xyz;
    float nl=saturate(dot(n,l));
    float3 radiance_sum=float3(0,0,0);
    if (nl>0) {
        radiance_sum=direct_light(base,f0,n,v,l,nv,nl,a2)*frame.intensity.xyz
            *visibility(shadow_map,frame,world,nl);
    }
    if (frame.intensity.w>0) {
        radiance_sum+=frame.intensity.w*indirect_light(sky,base,f0,n,v,nv,a2,frame.extent.z);
    }
    return float4(min(radiance_sum,65504.0f),1);
}
