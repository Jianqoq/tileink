uint count = uint(BONE(0).x);
if (i >= count) return;
uint rigs = 1u + (count + 3u)/4u;
uint mesh = rigs + 4u*uint(BONE(1u+i/4u)[i%4u]);
uint a = rigs + 4u*uint(BONE(0).y) + i*8u;
// Column vectors. Compose inverse(mesh world) * joint world * inverse bind.
float4 basis[4];
for(uint c=0;c<4;c++){
    float4 v=BONE(a+c);
    basis[c]=BONE(mesh)*v.x+BONE(mesh+1u)*v.y+BONE(mesh+2u)*v.z+BONE(mesh+3u)*v.w;
}
for(uint k=0;k<4;k++){
    float4 q=BONE(a+4u+k);
    float4 col=basis[0]*q.x+basis[1]*q.y+basis[2]*q.z+basis[3]*q.w;
    JOINT(i*4u+k,col);
}
