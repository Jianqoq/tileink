// ReSTIR PT Enhanced (Lin, Kettunen & Wyman, 2026). Reservoirs live
// in primary sample space. A seed identifies a complete path tree. Its
// event selects one NEE edge or the complementary BSDF endpoint, never
// an independent random length. The unchanged material and light samplers
// in the integrator supply both the initial samples and shifted ones.
struct TiPtSurface {
    float3 position,normal,view;
    uint2 face;
    float2 uv;
};

// Reconnect in triangle coordinates. A world point alone can land on
// a neighbouring triangle when traced back from a different origin.
// A chart is either a triangle at a particular vertex, an environment
// direction or an analytic/mesh light key. Depth 0 denotes random replay.
// Transport accepts at most 32 bounces. Codes 62 and 63 are disjoint from
// every possible finite vertex and fit in the six spare source-index bits.
static const uint ti_pt_infinity=62u,ti_pt_emitter=63u;
struct TiPtLink {
    uint depth;
    uint2 face;
    float2 uv;
    float density;
};
struct TiPtEdge {
    float3 normal;
    float pdf;
};
struct TiPtDraw {
    uint source,frame,event;
    float target,mass,confidence;
    TiPtLink link;
};

struct TiPtColor { float3 rgb,diffuse; };
struct TiPtState {
#if TI_PT_TEMPORAL && TI_FILTER_OUTPUT
    float3 prior_position;
#endif
    TiPtSurface surface;
    TiPtDraw draw;
    TiPtColor selected;
#if !TI_DISTANT_PATH
    TiPtColor paid;
#endif
};

uint ti_pt_index(uint2 p){return p.x+settings.region.x*p.y;}
// Translate the reciprocal matching every frame. A permutation on the
// padded viewport keeps partial groups converged and visits each pixel
// exactly once. Pairs that straddle the viewport wrap stay unpaired.
uint2 ti_pt_pair(inout uint2 p,uint2 size,uint frame,uint seed){
    uint stream=ti_pcg(frame)^seed;
    uint2 offset=uint2(stream,stream>>8u)&7u;
    uint2 extent=(size+7u)&~7u;
    uint lane=(p.x&7u)+8u*(p.y&7u);
    uint tile=(p.x&~7u)+(p.y&~7u)*size.x;
    uint mask=1u+ti_pcg(tile^stream)%63u;
    uint2 other=(p^uint2(mask&7u,mask>>3u))+offset;
    p+=offset;
    bool wrap=any((p>=extent)!=(other>=extent));
    p-=uint2(p>=extent)*extent;
    return uint2(lane,wrap?lane:(lane^mask));
}

float ti_pt_random(uint2 p,uint id){
    uint s=ti_pcg(settings.options.x^ti_pcg(settings.region.w)^0x41b16143u);
    return ti_unit(ti_pcg(ti_pcg(s^ti_pt_index(p))^(id*0x9e3779b9u)));
}

// Eq. 5 of Lin et al. (2026). The comparison is in area measure.
// The first vertex and view set the footprint for the entire path.
float ti_pt_footprint(TiPtSurface s){
    // Orthographic rays have no pinhole. Their footprint is constant
    // across depth. The homogeneous direction is not an eye position.
    if(TI_RAW(6u).y==0u){
        float pixel=asfloat(TI_RAW(6u).x);
        return pixel*pixel/max(1e-5f,abs(dot(s.normal,s.view)));
    }
    float3 eye=asfloat(TI_RAW(2u)).xyz-s.position;
    // The primary PDF is 1/(4*pi). It divides the projected area,
    // just like the scattering PDF in the two non-primary footprints.
    return (0.0002f*12.5663706f)*dot(eye,eye)/max(1e-5f,abs(dot(s.normal,s.view)));
}
TiPtEdge ti_pt_edge(float3 normal,TiLobes l,TiScatter x){
    TiPtEdge edge;
    edge.normal=normal;
    edge.pdf=x.delta==0u && min(l.alpha.x,l.alpha.y)>=0.04f?x.pdf:0;
    return edge;
}

// Choose the first invertible edge, after any number of specular or
// near-field events. A direct sample and the BSDF continuation at the
// same vertex have different outgoing PDFs. Never share that test.
TiPtLink ti_pt_link(TiPtLink a,TiPtSurface s,TiHit h,TiPtEdge incoming,
                    float outgoing,float3 plane,float3 view,uint depth){
    if(a.depth!=0u || depth==0u || !(incoming.pdf>0 && outgoing>=0))return a;
    float d2=h.t*h.t;
    float forward=incoming.pdf*abs(dot(view,h.normal));
    float reverse=outgoing*abs(dot(view,incoming.normal));
    // |e x f| transforms to barycentric measure on a deforming triangle.
    float density=forward*length(plane)/d2;
    if(density>0 && isfinite(density) && max(forward,reverse)*ti_pt_footprint(s)<=d2){
        a.depth=depth;
        a.face=uint2(h.obj,h.prim);
        a.uv=h.uv;
        a.density=density;
    }
    return a;
}
TiPtLink ti_pt_direction(float3 d,float pdf){
    TiPtLink a=(TiPtLink)0;
    a.depth=ti_pt_infinity;
    a.face.x=asuint(d.x);
    a.uv=d.yz;
    a.density=pdf;
    return a;
}
float3 ti_pt_dir(TiPtLink a){return float3(asfloat(a.face.x),a.uv);}

TiPtLink ti_pt_escape(TiPtLink a,float3 dir,float pdf,bool atom){
#if TI_TERMINAL_VISIBILITY
    if(a.depth==0u && !atom)a=ti_pt_direction(dir,pdf);
#endif
    return a;
}
// An NEE light, unlike a BSDF continuation, can always be kept if
// no earlier vertex qualifies. The area draw is independent of the
// receiver in unit-square coordinates. A sky draw is stored in solid
// angle because its mixture *does* depend on the receiver.
TiPtLink ti_pt_light(TiPtLink a,TiConnection c){
    if(a.depth!=0u)return a;
    if(TI_RAW(0).x!=0u && c.key==settings.region.z-1u)
        return ti_pt_direction(c.ray.direction,c.mass*c.ray.density);
    a.depth=ti_pt_emitter;
    a.face.x=c.key;
    a.density=c.mass;
    return a;
}

// The integrator compensates survivors in throughput. Include that
// compensation exactly once in the initial weight. The target evaluated
// by deterministic replay excludes every roulette dimension.
void ti_pt_offer(inout TiPtState s,uint2 p,uint event,float3 value,float3 diffuse,
                 float survival,TiPtLink link){
    float weight=ti_luma(value);
    if(!(s.draw.confidence>0 && weight>0 && isfinite(weight)))return;
#if !TI_DISTANT_PATH
    s.paid.rgb+=value;
    s.paid.diffuse+=diffuse;
#endif
    s.draw.mass+=weight;
    if(ti_pt_random(p,event)*s.draw.mass<weight){
        s.draw.event=event;
        s.draw.target=weight*survival;
        s.draw.link=link;
        s.selected.rgb=value/weight;
        s.selected.diffuse=diffuse/weight;
    }
}

#if TI_PT_SHUFFLE
// Return the index of the rank-th set bit. Only called with a valid
// rank. The five popcounts are independent of the number of jobs.
uint ti_pt_select_lane(uint mask,uint rank){
    uint x=0;
    [unroll]for(uint half_width=16u;half_width>0u;half_width>>=1u){
        uint n=countbits(mask&((1u<<half_width)-1u));
        uint upper=uint(n<=rank);
        x+=half_width*upper;
        mask>>=half_width*upper;
        rank-=n*upper;
    }
    return x;
}

// Only the inverse temporal shift needs a different receiver. Its
// result is a scalar. Lend it to an idle lane before moving the much
// larger receiver, RGB or diffuse records. Long queues have priority
// when there aren't enough idle lanes to eliminate the third round.
uint ti_pt_assign(inout uint jobs,out uint result_lane){
    uint lane=WaveGetLaneIndex();
    uint idle=WaveActiveBallot(jobs==0u).x;
    uint send=WaveActiveBallot((jobs&1u)!=0u && jobs>1u).x;
    uint busy=WaveActiveBallot(jobs==7u).x;
    uint spare=WaveActiveBallot(jobs==2u || jobs==4u).x;
    if(countbits(busy)>countbits(idle)){idle|=spare;send=busy;}
    result_lane=lane;
    uint src=lane;
    if(WaveGetLaneCount()==32u && send!=0u && idle!=0u){
        bool own=(jobs&1u)!=0u;
        uint pool=own?send:idle;
        uint other=own?idle:send;
        uint rank=countbits(pool&((1u<<lane)-1u));
        bool moved=(pool&(1u<<lane))!=0u && rank<countbits(other);
        uint peer=moved?ti_pt_select_lane(other,rank):lane;
        result_lane=own?peer:lane;
        src=own?lane:peer;
        jobs^=uint(moved);
    }
    return src;
}

TiPtDraw ti_pt_inverse(TiPtDraw d,uint i){
    // A set job bit guarantees a positive target. The shift does not
    // use the donor's RIS mass or its confidence.
    d.source=WaveReadLaneAt(d.source,i);
    d.event=WaveReadLaneAt(d.event,i);
    d.frame=WaveReadLaneAt(d.frame,i);
    d.link.depth=WaveReadLaneAt(d.link.depth,i);
    d.link.face=WaveReadLaneAt(d.link.face,i);
    d.link.uv=WaveReadLaneAt(d.link.uv,i);
    d.link.density=WaveReadLaneAt(d.link.density,i);
    d.target=1;
    return d;
}

// An idle worker has no inverse of its own. Never let a borrowed
// value enter the worker's balance weights (including C == 0).
float ti_pt_collect(float reverse,uint result_lane,bool owns_inverse){
    float value=WaveReadLaneAt(reverse,result_lane);
    return owns_inverse?value:0;
}
#endif
