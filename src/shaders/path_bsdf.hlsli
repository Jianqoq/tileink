// All PDFs below use solid angle at the hit. Directions point away from
// the interface. The local frame places the incident hemisphere at +Z.
#define PI_PT 3.14159265359f
uint permute_bits(uint x){
    x=(x^(x>>16u))*0x7feb352du;
    x=(x^(x>>15u))*0x846ca68bu;
    return x^(x>>16u);
}
float random_dimension(uint seed,uint dim){
    return (float(permute_bits(seed+dim*0x9e3779b9u)>>9u)+0.5f)/8388608.0f;
}
float2 pair_at(uint seed,uint dim){
    return float2(random_dimension(seed,dim),random_dimension(seed,dim+1u));
}
float3 cosine_sample(float2 u){
    float a=2.0f*PI_PT*u.x;
    return float3(sqrt(u.y)*float2(cos(a),sin(a)),sqrt(1.0f-u.y));
}
struct Axes{float3 x;float3 y;float3 z;};
Axes axes_for(float3 n){
    Axes basis;
    basis.z=n;
    basis.x=normalize(cross(abs(n.y)<0.9f?float3(0,1,0):float3(0,0,1),n));
    basis.y=cross(n,basis.x);
    return basis;
}
float3 to_ws(Axes b,float3 v){return b.x*v.x+b.y*v.y+b.z*v.z;}
float3 to_ts(Axes b,float3 v){return float3(dot(b.x,v),dot(b.y,v),dot(b.z,v));}
// Stretch the incident direction to a sphere, sample the visible spherical
// cap and undo the stretch to obtain a GGX visible microfacet normal.
float3 visible_ggx(float3 v,float alpha,float2 u){
    float3 eye=normalize(float3(v.xy*alpha,v.z));
    float z=1.0f-u.x*(1.0f+eye.z);
    float a=2.0f*PI_PT*u.y;
    float3 h=eye+float3(sqrt(max(0.0f,1.0f-z*z))*float2(cos(a),sin(a)),z);
    return normalize(float3(h.xy*alpha,max(1.e-8f,h.z)));
}
float mis_weight(float a,float b){
    float ratio=b/max(a,1.e-20f);
    return 1.0f/(1.0f+ratio*ratio);
}
float max_rgb(float3 v){return max(max(v.x,v.y),v.z);}
struct Closure{
    float3 albedo;
    float3 f0;
    float alpha;
    float p_spec;
};
float3 schlick_pt(float3 f0,float c){
    return f0+(1.0f-f0)*pow(1.0f-saturate(c),5.0f);
}
float projected_length(float z,float a2){return sqrt(a2+(1.0f-a2)*z*z);}
// xyz is f*cos(theta), w is the full mixture PDF. The smooth delta
// lobe is evaluated directly on its discrete event and has no density here.
float4 evaluate_lobes(Closure m,float3 v,float3 l){
    if(l.z<=0.0f)return float4(0,0,0,0);
    float3 h=normalize(v+l);
    float cosine=dot(v,h);
    float3 f=m.p_spec>0.0f?schlick_pt(m.f0,cosine):float3(0,0,0);
    float pdf=l.z/PI_PT;
    float4 value=float4(m.albedo*(1.0f-f),1.0f-m.p_spec)*pdf;
    if(m.alpha>0.0f && m.p_spec>0.0f){
        float a2=m.alpha*m.alpha;
        float t=dot(h.xy,h.xy)+a2*h.z*h.z;
        float d=a2/(PI_PT*t*t);
        float g=projected_length(v.z,a2);
        float visibility=0.5f/(g*l.z+projected_length(l.z,a2)*v.z);
        value.rgb+=f*(l.z*d*visibility);
        value.w+=m.p_spec*0.5f*d/(v.z+g);
    }
    return value;
}
float dielectric_fresnel(float cosine,float eta){
    float s2=eta*eta*(1.0f-cosine*cosine);
    if(s2>=1.0f)return 1.0f;
    float ct=sqrt(1.0f-s2);
    float a=(eta*cosine-ct)/(eta*cosine+ct);
    float b=(cosine-eta*ct)/(cosine+eta*ct);
    return 0.5f*(a*a+b*b);
}
