// Preorder traversal of two levels of BVH. Ray parameters stay in world
// units even for mirrored or non-uniformly scaled instances.
#ifndef INSTANCE_ROWS
#define INSTANCE_ROWS 5u
#endif
struct RayHit{float t;uint material;float3 n;uint entering;uint face;float2 bary;};
#ifdef INLINE_RAYS
RayHit closest_hit(SCENE_ARGS float3 o,float3 d,float limit,bool shadow){
    RayHit hit;
    hit.t=limit;hit.material=0u;hit.n=float3(0,0,0);hit.entering=0u;hit.face=0u;hit.bary=float2(0,0);
#ifdef __METAL_VERSION__
    raytracing::intersector<raytracing::triangle_data,raytracing::instancing> tracer;
    tracer.accept_any_intersection(shadow);
    raytracing::ray ray(o,d,1.e-8f,limit);
    auto q=tracer.intersect(ray,nodes);
    if(q.type==raytracing::intersection_type::none)return hit;
    uint instance_id=q.instance_id;
    uint tri=q.primitive_id;
    hit.t=q.distance;
    hit.bary=q.triangle_barycentric_coord;
#else
    RayDesc ray;
    ray.Origin=o;ray.Direction=d;ray.TMin=1.e-8f;ray.TMax=limit;
    RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
    q.TraceRayInline(nodes,shadow?RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH:RAY_FLAG_NONE,255,ray);
    while(q.Proceed()){}
    if(q.CommittedStatus()!=COMMITTED_TRIANGLE_HIT)return hit;
    uint instance_id=q.CommittedInstanceID();
    uint tri=q.CommittedPrimitiveIndex();
    hit.t=q.CommittedRayT();
    hit.bary=q.CommittedTriangleBarycentrics();
#endif
    uint k=uint(cfg.lo.w)+INSTANCE_ROWS*instance_id;
    hit.material=k+3u;
    if(shadow)return hit;
    uint f=3u*(BITS(DATA(objects,k+3u).w)+tri);
    hit.face=f;
    float3 n=cross(DATA(faces,f+1u).xyz,DATA(faces,f+2u).xyz);
    hit.n=normalize(n.x*DATA(objects,k).xyz+n.y*DATA(objects,k+1u).xyz+n.z*DATA(objects,k+2u).xyz);
    hit.entering=uint(dot(hit.n,d)<=0.0f);
    if(hit.entering==0u)hit.n=-hit.n;
    return hit;
}
#else
float3 inverse_direction(float3 d){
    float3 a=1.0f/max(abs(d),float3(1.e-20f,1.e-20f,1.e-20f));
    return a*(2.0f*step(float3(0,0,0),d)-1.0f);
}
bool intersects(float3 a,float3 b,float3 origin,float3 inv,float limit){
    float3 u=(a-origin)*inv,v=(b-origin)*inv;
    float3 near_t=min(u,v),far_t=max(u,v);
    float end=min(limit,min(far_t.x,min(far_t.y,far_t.z)));
    return max(0.0f,max(near_t.x,max(near_t.y,near_t.z)))<=end+9.5367432e-7f*abs(end);
}
RayHit closest_hit(SCENE_ARGS float3 o,float3 d,float limit,bool shadow){
    RayHit hit;
    hit.t=limit;hit.material=0u;hit.n=float3(0,0,0);hit.entering=0u;hit.face=0u;hit.bary=float2(0,0);
    float3 inv=inverse_direction(d);
    uint top=0u;
    while(top<uint(cfg.lo.w)){
        float4 lo=DATA(objects,top);
        float4 hi=DATA(objects,top+1u);
        if(!intersects(lo.xyz,hi.xyz,o,inv,hit.t)){top=2u*BITS(lo.w);continue;}
        top+=2u;
        uint entry=BITS(hi.w);
        for(uint i=0u;i<(entry&7u);i++){
            uint k=uint(cfg.lo.w)+INSTANCE_ROWS*((entry>>3u)+i);
            float4 a=DATA(objects,k);
            float4 b=DATA(objects,k+1u);
            float4 c=DATA(objects,k+2u);
            float4 origin=float4(o,1.0f);
            float3 local_o=float3(dot(a,origin),dot(b,origin),dot(c,origin));
            float3 ray=float3(dot(a.xyz,d),dot(b.xyz,d),dot(c.xyz,d));
            float3 rcp_dir=inverse_direction(ray);
            uint at=BITS(DATA(objects,k+3u).w);
            uint end=BITS(DATA(nodes,at*2u).w);
            while(at<end){
                float4 left=DATA(nodes,at*2u);
                float4 right=DATA(nodes,at*2u+1u);
                if(!intersects(left.xyz,right.xyz,local_o,rcp_dir,hit.t)){at=BITS(left.w);continue;}
                at++;
                uint meta=BITS(right.w);
                for(uint j=0u;j<(meta&7u);j++){
                    uint f=((meta>>3u)+j)*3u;
                    float3 t=local_o-DATA(faces,f).xyz;
                    float3 u=DATA(faces,f+1u).xyz;
                    float3 v=DATA(faces,f+2u).xyz;
                    float3 h=cross(ray,v);
                    float det=dot(u,h);
                    if(abs(det)<1.e-20f)continue;
                    // A rounded edge can be negative on both triangles.
                    // Bound cancellation by the absolute dot product terms
                    // rather than applying a world-space expansion.
                    float x=dot(t,h)/det;
                    float3 q=cross(t,u);
                    float y=dot(ray,q)/det;
                    float eps=4.7683716e-7f*(1.0f+min(4.0f,(dot(abs(t),abs(h))+dot(abs(ray),abs(q)))/abs(det)));
                    if(x < -eps||y < -eps||x+y>1.0f+eps)continue;
                    float dist=dot(v,q)/det;
                    if(dist>0.0f && dist<hit.t){
                        hit.t=dist;
                        hit.material=k+3u;
                        hit.face=f;hit.bary=float2(x,y);
                        if(shadow)return hit;
                        float3 n=cross(u,v);
                        hit.n=normalize(n.x*a.xyz+n.y*b.xyz+n.z*c.xyz);
                        hit.entering=uint(dot(hit.n,d)<=0.0f);
                        if(hit.entering==0u)hit.n=-hit.n;
                    }
                }
            }
        }
    }
    return hit;
}
#endif
#ifndef OPTICAL_PATH
float3 probe_axis(uint i){
    float3 n=float3(0,0,0);
    n[i/2u]=(i&1u)==0u?1.0f:-1.0f;
    return n;
}
float3 probe_direction(uint i){
    float3 axis=probe_axis(i/64u);
    float3 up=axis.y==0.0f?float3(0,1,0):float3(0,0,1);
    return axis+cross(axis,up)*((float(i%8u)-3.5f)*0.25f)-up*((float(i/8u%8u)-3.5f)*0.25f);
}
float3 indirect_at(GRID_ARGS float3 point_ws,float3 n){
    float3 size=cfg.hi.xyz-cfg.lo.xyz;
    float side=cfg.info.z;
    float3 q=saturate((point_ws-cfg.lo.xyz)/size)*(side-1.0f);
    float3 base=min(floor(q),side-2.0f);
    float3 sum=float3(0,0,0);
    float total=0.0f;
    for(uint i=0u;i<8u;i++){
        float3 at=base+float3(i&1u,(i>>1u)&1u,i>>2u);
        float3 f=1.0f-abs(at-q);
        uint row=4u*uint(dot(at,float3(1,side,side*side)))+3u;
        float3 delta=(q-at)*size/(side-1.0f);
        // Match the CPU reference and the secondary probe lookup.
        float dist=length(delta);
        float3 dir=delta/max(dist,1.e-10f);
        float limit=1.0f;
        float4 m=float4(0,0,0,0);
        for(uint axis=0u;axis<3u;axis++){
            float axisWeight=dist<1.e-10f?float(axis==0u):dir[axis]*dir[axis];
            float4 tap=FETCH(history,90u+2u*axis+uint(delta[axis]<0.0f),row);
            m+=axisWeight*tap;
            limit=min(limit,axial_visibility(tap.xyz,abs(delta[axis])/length(size),axisWeight));
        }
        float excess=max(0.0f,dist/length(size)-m.x);
        float variance=max(1.e-6f,m.y-m.x*m.x);
        float vis=min(limit,variance/(variance+excess*excess));
        float facing=dist<1.e-10f?1.0f:max(0.0f,1.0f-dot(dir,n))*0.5f;
        float w=f.x*f.y*f.z*vis*vis*vis*m.a*facing*facing;
        for(uint j=0u;j<3u;j++){
            sum+=w*n[j]*n[j]*FETCH(history,84u+j*2u+uint(n[j]<0.0f),row).rgb;
        }
        total+=w;
    }
    return sum/max(1.e-4f,total);
}
#endif
