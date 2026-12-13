// Rebuild the original faceted meshes. Repeated props share glTF mesh IDs.
// Run with node games/cloudstep/tools/islands.mjs from any working directory.
import { writeFileSync } from 'node:fs'
const doc = {asset:{version:'2.0',generator:'Cloudstep'},scene:0,scenes:[{nodes:[]}],
  nodes:[],meshes:[],materials:[],accessors:[],bufferViews:[]}
const chunks=[], cache=new Map(), tau=2*Math.PI
let offset=0
function floats(values,position=false){
  const bytes=Buffer.from(new Float32Array(values).buffer)
  const view=doc.bufferViews.push({buffer:0,byteOffset:offset,byteLength:bytes.length})-1
  chunks.push(bytes)
  offset+=bytes.length
  const d={bufferView:view,componentType:5126,count:values.length/3,type:'VEC3'}
  if(position){
    const bound=f=>[0,1,2].map(i=>f(...values.filter((_,j)=>j%3===i)))
    d.min=bound(Math.min);d.max=bound(Math.max)
  }
  return doc.accessors.push(d)-1
}
function material(name,hex,glow=0){
  const rgb=hex.match(/../g).map(x=>(parseInt(x,16)/255)**2.2)
  return doc.materials.push({name,pbrMetallicRoughness:{baseColorFactor:[...rgb,1],metallicFactor:0,roughnessFactor:.8},
    emissiveFactor:rgb.map(v=>v*glow)})-1
}
const moss=material('Meadow','6bca95'), grass=material('Sprout','ace271'), turf=material('Fern','287f72')
const stone=material('Basalt','566588'), rock=material('Slate','313d68'), frost=material('Mist','aec5d8')
const bark=material('Cedar','734752'), leaf=material('Juniper','187e72'), lime=material('Canopy','52bc82')
const coral=material('Vermilion','ff6541'), gold=material('Sunlight','ffb336',.45), ivory=material('Shell','ffedcc')
const navy=material('Indigo','253255'), aqua=material('Aqua','64edfb',.6), berry=material('Maple','ee654e')
const shapes={
  disc:[16,[[0,0],[1,0],[.94,-.6],[0,-.6]]],
  shelf:[12,[[0,0],[1,0],[.87,-.4],[.64,-.75],[.32,-1.1],[0,-1.25]]],
  pine:[8,[[0,1],[.84,.23],[1,.07],[.78,0],[0,0]]],
  gem:[6,[[0,.83],[.51,.09],[.43,-.23],[0,-.83]]],
  ball:[14,Array.from({length:11},(_,i)=>[Math.sin(i*Math.PI/10),Math.cos(i*Math.PI/10)])],
  pebble:[7,[[0,.9],[.74,.65],[1,0],[.65,-.8],[0,-1]]],
  block:[4,[[0,1],[1.414,1],[1.414,-1],[0,-1]],Math.PI/4]
}
function mesh(kind,mat){
  const key=kind+'-'+mat
  if(cache.has(key))return cache.get(key)
  const [sides,profile,angle=0]=shapes[kind],positions=[],normals=[]
  function face(a,b,c){
    const [x,y,z]=b.map((v,i)=>v-a[i]), [r,s,t]=c.map((v,i)=>v-a[i])
    const n=[y*t-z*s,z*r-x*t,x*s-y*r],len=Math.hypot(...n)
    if(len<1e-7)return
    for(const p of [a,b,c]){
      positions.push(...p);normals.push(...n.map(v=>v/len))
    }
  }
  function point(i,j){
    const [r,y]=profile[i],a=tau*j/sides+angle
    return [r*Math.cos(a),y,r*Math.sin(a)]
  }
  for(let i=1;i<profile.length;i++)for(let j=0;j<sides;j++){
    const a=point(i-1,j),b=point(i-1,j+1),c=point(i,j+1),d=point(i,j)
    face(a,b,c);face(c,d,a)
  }
  const attributes={POSITION:floats(positions,true),NORMAL:floats(normals)}
  const id=doc.meshes.push({name:key,primitives:[{attributes,material:mat}]})-1
  cache.set(key,id)
  return id
}
function add(parent,name,translation,scale,kind,mat){
  const n={name,translation}
  if(scale)n.scale=scale
  if(kind)n.mesh=mesh(kind,mat)
  const id=doc.nodes.push(n)-1
  ;(parent===null?doc.scenes[0].nodes:(doc.nodes[parent].children??=[])).push(id)
  return id
}
const hero=add(null,'Pip',[0,0,1.4])
const part=(n,p,s,k,m)=>add(hero,n,p,s,k,m)
part('Suit',[0,.76,0],[.34,.4,.25],'ball',coral)
part('Helmet',[0,1.33,0],[.47,.44,.44],'ball',ivory)
part('Visor',[0,1.32,-.24],[.41,.32,.29],'ball',navy)
part('Beacon',[0,1.8,.03],[.085,.12,.085],'ball',gold)
part('Pack',[0,.81,.22],[.23,.25,.11],'block',navy)
part('Battery',[0,.83,.34],[.13,.045,.018],'block',aqua)
part('Scarf',[0,1.05,0],[.38,.11,.32],'ball',gold)
for(const side of [-1,1]){
  const sign=side<0?'L':'R'
  part('Lens '+sign,[side*.146,1.31,-.514],[.039,.078,.018],'ball',aqua)
  part('Receiver '+sign,[side*.451,1.31,0],[.09,.16,.14],'ball',coral)
  for(const leg of [false,true]){
    const joint=part((leg?'Leg ':'Arm ')+sign,[side*(leg?.17:.38),leg?.53:.94,0])
    add(joint,'Joint',[0,-.18,0],[.117,.235,.119],'ball',navy)
    add(joint,leg?'Boot':'Glove',[0,-.38,leg?-.052:0],[.148,.145,leg?.21:.15],'ball',leg?coral:ivory)
  }
}
function tree(group,x,y,z,h,autumn){
  const root=add(group,'Sapling',[x,y,z],[h,h,h])
  add(root,'Cedar',[0,.4,0],[.095,.4,.095],'block',bark)
  for(let j=0;j<3;j++){
    const r=.62-.115*j
    add(root,'Leaves',[0,.44+j*.41,0],[r,1,r],'pine',autumn?[berry,coral,gold][j]:[leaf,turf,lime][j])
  }
}
function island(parent,x,y,z,r,k){
  const root=add(parent,'Isle '+k,[x,y,z],[r,1,r],'disc',moss)
  add(root,'Earth',[0,-.22,0],[1,1,1],'disc',turf)
  add(root,'Cliff',[0,-.61,0],[.95,r*.86,.95],'shelf',stone)
  add(root,'Keel',[0,-r*.68,0],[.71,r*.79,.71],'shelf',rock)
  return root
}
const course=[[0,0,0,3.7],[-.85,.35,-6.5,2.25],[.55,.8,-11.9,2.15],[1.8,1.12,-17.4,2.25],[-.1,1.35,-23,2.2],[-1.4,1.75,-28.5,2.22],[0,2.1,-35,3.5]]
for(const [i,[x,y,z,r]] of course.entries()){
  island(null,x,y,z,r,i)
  const props=add(null,'Garden '+i,[x,y,z])
  tree(props,(i%2?1:-1)*.72*r,0,-.23*r,1.1+(i%3)*.32,i%3===1)
  for(let j=0;j<10;j++){
    const s=j%2?1:-1, a=Math.sin(j*17+i)*.54
    const u=s*(.55+.27*Math.abs(Math.sin(j*3.5)))*r,v=a*r
    add(props,'Leaf tuft',[u,.04,v],[.16,.13,.16],'pebble',j%2?grass:lime)
    add(props,'Bloom',[u,.18,v],[.07,.085,.07],'pebble',[gold,ivory,coral][j%3])
  }
  if(i!==6){
    for(const s of [-1,1]){
      add(props,'Marker',[s*.8,.21,-r*.81],[.055,.23,.055],'block',navy)
      add(props,'Beacon',[s*.8,.44,-r*.81],[.104,.105,.104],'ball',gold)
    }
  }
  if(i>0&&i<6){
    const spark=add(null,'Prism '+i,[x,y+.94,z],null,'gem',gold)
    add(spark,'Light',[0,0,0],[1.08,.28,1.08],'gem',ivory)
  }
}
const gate=add(null,'Summit',[0,2.1,-35])
for(const x of [-1.28,1.28]){
  add(gate,'Pillar',[x,1.5,0],[.15,1.5,.15],'block',coral)
  add(gate,'Base',[x,.28,0],[.25,.28,.25],'block',navy)
}
add(gate,'Lintel',[0,3.,0],[1.9,.19,.32],'block',navy)
add(gate,'Crown',[0,3.24,0],[2.06,.08,.34],'block',gold)
add(gate,'Signal',[0,2.6,0],[.24,.33,.24],'gem',aqua)
const horizon=add(null,'Archipelago',[0,0,0])
for(let i=0;i<64;i++){
  const x=(i%2?1:-1)*(10+((i*7)%23)),z=6-(i%19)*3.6,y=1.5+Math.sin(i*8)*4,r=1.25+i%5*.39
  const far=add(horizon,'Distant isle',[x,y,z])
  add(far,'Ridge',[0,-.4,0],[r,4+i%6,r],'shelf',i%3?stone:frost)
  add(far,'Grove',[0,0,0],[r,1,r],'disc',i%3?lime:moss)
  tree(far,0,0,0,1+i%4*.5,i%5===0)
}
const binary=Buffer.concat(chunks)
doc.buffers=[{byteLength:binary.length}]
const u32=n=>{const b=Buffer.alloc(4);b.writeUInt32LE(n);return b}
let json=Buffer.from(JSON.stringify(doc))
json=Buffer.concat([json,Buffer.alloc((4-json.length%4)%4,32)])
writeFileSync(new URL('../assets/Garden.glb',import.meta.url),Buffer.concat([Buffer.from('glTF'),u32(2),
  u32(28+json.length+binary.length),u32(json.length),Buffer.from('JSON'),json,u32(binary.length),Buffer.from('BIN\0'),binary]))
