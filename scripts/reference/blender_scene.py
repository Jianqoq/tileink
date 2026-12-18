"""Run in Blender background mode. Export the evaluated mesh used by Cycles."""
import argparse
import json
import sys
from math import radians
from pathlib import Path
import bpy
import numpy as np
from mathutils import Vector
sys.path.insert(0, str(Path(__file__).parent))
import workshop
import panorama
from benchmark import SCENES


def export(scene, materials, folder):
    groups = {}
    dg = bpy.context.evaluated_depsgraph_get()
    for obj in scene.objects:
        if obj.type != 'MESH':
            continue
        ev = obj.evaluated_get(dg)
        mesh = ev.to_mesh()
        mesh.calc_loop_triangles()
        tri = np.empty((len(mesh.loop_triangles),3), 'i')
        mesh.loop_triangles.foreach_get('loops',tri.ravel())
        loops = np.empty(len(mesh.loops),'i')
        mesh.loops.foreach_get('vertex_index', loops)
        positions = np.empty((len(mesh.vertices),3),'f')
        mesh.vertices.foreach_get('co',positions.ravel())
        normals = np.empty((len(loops),3),'f')
        mesh.corner_normals.foreach_get('vector',normals.ravel())
        uv = np.zeros((len(loops),2),'f')
        if mesh.uv_layers.active:
            mesh.uv_layers.active.data.foreach_get('uv',uv.ravel())
        world = np.asarray(ev.matrix_world)
        xyz = positions @ world[:3,:3].T + world[:3,3]
        n = normals @ np.linalg.inv(world[:3,:3])
        n /= np.maximum(np.linalg.norm(n,axis=1,keepdims=True),1e-12)
        if np.linalg.det(world[:3,:3]) < 0:
            tri = tri[:,::-1]
        stream = np.column_stack((xyz[loops],n,uv))[tri.ravel()].astype('<f4')
        # Imported objects can have several materials per mesh. Preserve
        # triangle order within a slot and keep separate closed glass shells.
        slot = np.empty(len(tri), 'i')
        mesh.loop_triangles.foreach_get('material_index', slot)
        for index in np.unique(slot):
            name = mesh.materials[index].name
            key = (name, obj.name if materials[name]['glass'] else '')
            groups.setdefault(key, []).append(stream.reshape(-1,3,8)[slot == index].reshape(-1,8))
        ev.to_mesh_clear()
    out = []
    with (folder/'triangles.bin').open('wb') as data:
        for (name,_),parts in groups.items():
            vertex = np.concatenate(parts)
            if not np.isfinite(vertex).all() or len(vertex)%3:
                raise ValueError(name)
            out.append(dict(name=name,count=len(vertex),**materials[name]))
            vertex.tofile(data)
    return out


def floats(path, rgb):
    img = bpy.data.images.load(str(path),check_existing=False)
    arr = np.empty(len(img.pixels),'f')
    img.pixels.foreach_get(arr)
    arr.reshape(img.size[1],img.size[0],4)[::-1,:,:3].copy().tofile(rgb)
    bpy.data.images.remove(img)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('folder',type=Path)
    ap.add_argument('--width',type=int,default=480)
    ap.add_argument('--height', type=int, help='native output height, default 2/3 of width')
    ap.add_argument('--samples',type=int,default=512)
    ap.add_argument('--frames',type=int,default=1)
    ap.add_argument('--assets', type=Path, help='Khronos glTF-Binary directory, see imported.py')
    ap.add_argument('--finishes', action='store_true',help='paired layered, textured and absorbing material data')
    ap.add_argument('--detail',action='store_true',help='additional physical features for the four industrial sets')
    ap.add_argument('--glass-roughness',type=float,help='override solid glass in both exports')
    ap.add_argument('--stress', action='store_true', help='foreground disocclusion and animated key light')
    ap.add_argument('--hdri', type=Path, help='scene-linear HDR or EXR environment')
    ap.add_argument('--yaw', type=float, default=0., help='world rotation about +Z in degrees')
    ap.add_argument('--turn', type=float, default=0., help='degrees per frame with a fixed camera')
    ap.add_argument('--world-only', action='store_true', help='remove both studio panels')
    ap.add_argument('--scene',choices=[*SCENES, 'lounge', 'atrium'],default='workshop')
    ap.add_argument('--cpu',action='store_true')
    args = ap.parse_args(sys.argv[sys.argv.index('--')+1:])
    height = args.width*2//3 if args.height is None else args.height
    if min(args.width, height, args.samples, args.frames) < 1:
        ap.error('resolution, samples and frames must be positive')
    if (args.turn or args.yaw) and not args.hdri:
        ap.error('rotation requires --hdri')
    if args.stress and args.world_only:
        ap.error('the stress test requires a key light')
    yaws = panorama.angles(args.yaw, args.turn, args.frames)
    out=args.folder.resolve()
    out.mkdir(exist_ok=True,parents=True)
    if args.scene == 'lounge' and not args.assets:
        ap.error('the furnished lounge requires --assets')
    if args.assets and (args.detail or args.scene not in ('automotive','machine','glass','interior','lounge')):
        ap.error('select a single imported industrial layout')
    materials=workshop.build(args.scene, args.assets)
    textures = []
    if args.finishes:
        import finishes
        textures = finishes.apply(materials, out)
    if args.detail:
        if args.scene not in ('interior','machine','glass','automotive'):
            ap.error('detailed export requires an industrial scene')
        import details
        details.add(args.scene)
    if args.glass_roughness is not None:
        if not 0 <= args.glass_roughness <= 1 or not any(m['glass'] for m in materials.values()):
            ap.error('expected a scene with glass and roughness between zero and one')
        for name,mat in materials.items():
            if mat['glass']:
                mat['rough']=args.glass_roughness
                nodes=bpy.data.materials[name].node_tree.nodes
                nodes['Principled BSDF'].inputs['Roughness'].default_value=mat['rough']
    scene=bpy.context.scene
    scene.render.engine='CYCLES'
    if not args.cpu:
        addon=bpy.context.preferences.addons['cycles'].preferences
        addon.compute_device_type='OPTIX'
        addon.get_devices()
        for device in addon.devices:
            device.use=device.type=='OPTIX'
        if not any(d.use for d in addon.devices):
            raise RuntimeError("Select --cpu if OptiX is unavailable")
        scene.cycles.device='GPU'
    scene.cycles.samples=args.samples
    scene.cycles.max_bounces=6
    scene.cycles.transmission_bounces=6
    scene.cycles.glossy_bounces=6
    scene.cycles.diffuse_bounces=6
    scene.cycles.use_adaptive_sampling=False
    scene.cycles.use_denoising=False
    scene.cycles.seed=42
    scene.cycles.sample_clamp_indirect=0
    scene.cycles.sample_clamp_direct=0
    scene.cycles.blur_glossy=0
    scene.render.resolution_x=args.width
    scene.render.resolution_y=height
    scene.render.resolution_percentage=100
    scene.render.image_settings.file_format='OPEN_EXR'
    scene.render.image_settings.color_depth='32'
    scene.render.image_settings.color_mode='RGBA'
    scene.render.filter_size=1
    scene.cycles.pixel_filter_type='BOX'
    scene.view_settings.view_transform='Standard'
    scene.render.use_file_extension=True
    scene.world=bpy.data.worlds.new('Overcast fill')
    scene.world.use_nodes=True
    sky=[.23,.27,.34]
    scene.world.node_tree.nodes['Background'].inputs['Color'].default_value=(*sky,1)
    if args.hdri:
        environment, rotation = panorama.install(scene.world, args.hdri, out)
    for name,pos,size,rgb in [] if args.world_only else [
        ('Softbox',(-.39,-.20,.68),(.65,.38),[6.,5.6,4.9]),
        ('Rim',(.46,.245,.56),(.16,.42),[4.,5.6,7.5])]:
        if args.scene == 'water' and name == 'Softbox':
            # Concentrate the key to resolve caustics below a ripple.
            size, rgb = (.075, .055), [180., 168., 147.]
        bpy.ops.mesh.primitive_plane_add(size=1,location=pos)
        ob=bpy.context.object
        ob.name=name
        ob.scale=(*size,1)
        ob.rotation_euler=(Vector((0,0,.1))-ob.location).to_track_quat('Z','Y').to_euler()
        m=workshop.finish(name,(0.,0.,0.),spec=0)
        node=m.node_tree.nodes.get('Principled BSDF')
        node.inputs['Emission Color'].default_value=(*rgb,1)
        node.inputs['Emission Strength'].default_value=1
        materials[name]['emission']=rgb
        ob.data.materials.append(m)
    bpy.ops.object.camera_add()
    cam=bpy.context.object
    scene.camera=cam
    cam.data.lens=55
    cam.data.sensor_fit='HORIZONTAL'
    cam.data.sensor_width=36
    cam.data.clip_start=.01
    cam.data.clip_end=10.
    keys=[]
    scene.frame_end=args.frames
    eye,target = {
        'atrium': ((.46,-2.30,.46), (0,.18,.37)),
        'lounge': ((.21,-1.18,.37), (0,.12,.156)),
        'water': ((.17, -.78, .805), (0, 0, .046)),
        'optics': ((.321,-1.048,.475),(0,.012,.143)),
        'automotive': ((.73,-.865,.385),(0,0,.137)),
        'interior': ((.205,-1.18,.321),(0,.24,.185)),
        'machine': ((.43,-.97,.405),(0,0,.172)),
        'glass': ((.21,-1.06,.36),(0,0,.173)),
    }.get(args.scene, ((.265,-1.15,.435),(0,0,.148)))
    if args.stress:
        # The camera moves behind a stationary baffle. Its silhouette and
        # shadow reveal different receivers as the key light changes.
        p = Vector(eye).lerp(Vector(target), .46)
        # Sweep the detachable lens rather than covering the main subject.
        if args.scene == 'optics':
            p.x -= .139
        workshop.block('Baffle', p, (.026, .018, .32), bpy.data.materials['Black oxide'])
        key = bpy.data.materials['Softbox'].node_tree.nodes.get('Principled BSDF')
        strength = key.inputs['Emission Strength']
    bpy.context.view_layer.update()
    for frame in range(args.frames):
        offset = 0 if args.turn else .09*frame/max(1,args.frames-1)
        cam.location=(eye[0]-offset,*eye[1:])
        cam.rotation_euler=(Vector(target)-cam.location).to_track_quat('-Z','Y').to_euler()
        cam.keyframe_insert('location',frame=frame+1)
        cam.keyframe_insert('rotation_euler',frame=frame+1)
        entry = dict(eye=list(cam.location),target=list(target))
        if args.hdri:
            # Rotate the lookup vector by the inverse of the light's rotation.
            entry['environment_yaw'] = yaws[frame]
            rotation.default_value[2] = -yaws[frame]
            rotation.keyframe_insert('default_value', frame=frame+1)
        if args.stress:
            entry['key_light'] = .125 if args.frames//3 <= frame < 2*args.frames//3 else 1.
            strength.default_value = entry['key_light']
            strength.keyframe_insert('default_value', frame=frame+1)
        keys.append(entry)
    scene.frame_set(1)
    meta=dict(meshes=export(scene,materials,out),sky=sky,cameras=keys,lens=55.,sensor=36.,
              width=args.width,height=scene.render.resolution_y,samples=args.samples,
              blender=bpy.app.version_string,seed=42,bounces=6,scene=args.scene,detail=args.detail,finishes=args.finishes,textures=textures)
    if args.hdri:
        meta['environment'] = environment
    if args.assets:
        import imported
        meta['assets'] = imported.sources
    (out/'scene.json').write_text(json.dumps(meta,indent=2))
    print("Exported triangles",sum(m['count'] for m in meta['meshes'])//3,flush=True)
    bpy.ops.wm.save_as_mainfile(filepath=str(out/f'{args.scene}.blend'))
    for i in range(args.frames):
        scene.frame_set(i+1)
        path=out/f'cycles-{i}.exr'
        scene.render.filepath=str(path)
        bpy.ops.render.render(write_still=True)
        floats(path,out/f'cycles-{i}.rgb')
    # The glTF exporter can switch imported KHR_materials_variants slots
    # back to the original materials. Do not let it mutate the reference.
    scene.frame_set(1)
    bpy.ops.export_scene.gltf(filepath=str(out/f'{args.scene}.glb'),export_format='GLB',
                              export_apply=True,export_cameras=True,export_animations=False)


if __name__=='__main__':
    main()
