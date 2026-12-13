if (i >= uint(BONE(0).x)) return;
uint a=1u+i*12u;
// Column vectors. Compose inverse(mesh world) * joint world * inverse bind.
float4 basis[4];
for(uint c=0;c<4;c++){
    float4 v=BONE(a+4u+c);
    basis[c]=BONE(a)*v.x+BONE(a+1u)*v.y+BONE(a+2u)*v.z+BONE(a+3u)*v.w;
}
for(uint k=0;k<4;k++){
    float4 q=BONE(a+8u+k);
    float4 col=basis[0]*q.x+basis[1]*q.y+basis[2]*q.z+basis[3]*q.w;
    JOINT(i*4u+k,col);
}
