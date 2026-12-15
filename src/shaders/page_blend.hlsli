// Integer part is the atlas slot. The fraction carries the weight of
// the complete parent while a page arrives or retires. Match the lesser
// child weight at a shared edge, even if the two pages have different ages.
float fine_weight(float entry){
    return entry>0.0f?1.0f-(entry-floor(entry)):0.0f;
}
// Dense mode packs a 2x2 neighbourhood into one exact 24-bit integer.
// The fractional padding encodes the first child slot relative to parents.
float page_entry(DIRECTORY_PARAM,int row,int col,int base){
    if(base==0)return PAGE_AT(row,col);
    uint word=uint(PAGE_AT(row/2,col/2));
    uint code=(word>>uint(6*((row%2)*2+col%2)))&63u;
    return code==0u?0.0f:float(base-1)+float(code)*0.25f;
}
float page_blend(DIRECTORY_PARAM,int row,int2 cell,float2 local,float side,float entry,int base){
    int last=base>0?7:3;
    float width=min(12.0f,side*0.125f);
    float w=fine_weight(entry);
    // Bilinear interpolation of shared minima also considers the diagonal.
    // Both sides of an edge must see the same two endpoints for every age.
    int dx=local.x<width?-1:(side-local.x<width?1:0);
    int dy=local.y<width?-1:(side-local.y<width?1:0);
    int x=clamp(cell.x+dx,0,last);
    int y=row+clamp(cell.y+dy,0,last)-cell.y;
    if(x==cell.x&&y==row)return w;
    float2 t=smoothstep(float2(0,0),float2(width,width),min(local,side-local));
    float left=min(w,fine_weight(page_entry(PAGE_ARG,row,x,base)));
    float top=min(w,fine_weight(page_entry(PAGE_ARG,y,cell.x,base)));
    float corner=min(min(left,top),fine_weight(page_entry(PAGE_ARG,y,x,base)));
    return (1.0f-t.y)*(corner+(top-corner)*t.x)+t.y*(left+(w-left)*t.x);
}
#undef DIRECTORY_PARAM
#undef PAGE_AT
#undef PAGE_ARG
