"""Local, generated geometry and DDS fixtures for the static player importer."""
import json
from pathlib import Path
import struct
import tempfile
import unittest

from rtxpt_materials import _blocks, _tracks, import_scene, initial_light_states, package_files


class SourceMaterialTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.scene = self.root / 'test.scene.json'
        self.library = self.root / 'Materials'
        self.overrides = self.library / 'test.scene'
        self.overrides.mkdir(parents=True)
        self.name = 'shape.coating.material.json'
        self.channel = dict(attribute='emissiveIntensity', target='material:Coating',
                            mode='step', data=[dict(time=0, value=0), dict(time=1, value=4),
                                               dict(time=2, value=0)])
        self.scene.write_text(json.dumps(dict(animations=[dict(channels=[self.channel])])))
        header = bytearray(148)
        header[:4] = b'DDS '
        header[84:88] = b'DX10'
        struct.pack_into('<II', header, 12, 4, 8)
        struct.pack_into('<I', header, 28, 2)
        struct.pack_into('<4I', header, 128, 99, 3, 0, 1)
        self.dds = self.root / 'sample.dds'
        self.dds.write_bytes(header + bytes(range(48)))
        material = dict(BaseOrDiffuseColor=[1., .3, .1], UseSpecularGlossModel=True,
                        SpecularColor=[.9, .5, .2], Roughness=.3, IoR=1.7,
                        BaseTexture=dict(path='sample.png'), NormalTexture=dict(path='sample.dds'),
                        EnableNormalTexture=False, UseDonutEmissiveIntensity=True,
                        EmissiveColor=[0., 1., 0.], EmissiveIntensity=10., PSDDominantDeltaLobe=0)
        (self.library / self.name).write_text(json.dumps(material))
        self.material = material

    def test_mip_tail_and_invalid_format(self):
        img = _blocks(self.dds, self.root)
        self.assertEqual((img['size'], img['bc7_levels']), ([8, 4], 2))
        self.assertEqual((self.root / f"{img['id']}.bc7").read_bytes(), bytes(range(48)))
        data = bytearray(self.dds.read_bytes())
        self.dds.write_bytes(data[:-1])
        with self.assertRaises(ValueError):
            _blocks(self.dds, self.root)
        data[128] = 77
        self.dds.write_bytes(data)
        with self.assertRaises(ValueError):
            _blocks(self.dds, self.root)

    def test_initial_lamps_are_scoped_to_each_instance(self):
        model = dict(lights=[dict(name="one"), dict(name="two", enabled=False)])
        override = dict(name="one", autoOffTime=2., autoOnTime=1., autoOnOffTimeOffset=-1.)
        prop = dict(modelsLightsOverrides=[dict(lightOverrides=[override])])
        self.assertEqual(initial_light_states(model, prop), {"one": False, "two": False})
        override["autoOnOffTimeOffset"] = -3.
        self.assertEqual(initial_light_states(model, prop), {"one": True, "two": False})
        prop["components"] = [dict(type="Lighting", animTimeStart=2., animTimeStop=15.)]
        self.assertFalse(initial_light_states(model, prop)["one"])
        self.assertTrue(initial_light_states(model, {})["one"])

    def test_step_track_requires_strict_keys(self):
        self.channel['data'][1]['time'] = 0.
        with self.assertRaises(ValueError):
            _tracks(dict(animations=[dict(channels=[self.channel])]))

    def test_touching_shells_preserve_volume_in_any_face_order(self):
        material = dict(self.material, TransmissionFactor=1., ThinSurface=False,
                        VolumeAttenuationDistance=.75, VolumeAttenuationColor=[.5, .2, .1])
        override = self.overrides / self.name
        override.write_text(json.dumps(material))
        # Two tetrahedra touch along (0, 1). The two forward edges can
        # arrive before either of their reverse edges in the triangle stream.
        points = [(0,0,0), (0,1,0), (1,0,0), (0,0,1), (-1,0,0), (0,0,-1)]
        faces = [(0,1,2), (0,2,3), (0,3,1), (1,3,2),
                 (0,1,4), (0,4,5), (0,5,1), (1,5,4)]
        def resolve(order):
            data = b''.join(struct.pack('<3f20x', *points[i]) for j in order for i in faces[j])
            (self.root / '1.bin').write_bytes(data)
            obj = dict(material=dict(source_material=['Shape','coating']), geometry=1)
            import_scene(dict(objects=[obj], images=[]), self.root, self.scene)
            return obj['material']

        interleaved = [0,4,1,5,2,6,3,7]
        for order in (range(8), interleaved):
            solid = resolve(order)
            self.assertEqual(solid['thickness'], 1.)
            self.assertEqual(solid['distance'], .75)
            self.assertEqual(solid['attenuation'], [.5, .2, .1])
        self.assertIsNone(resolve(interleaved[:-1])['distance'])
        override.write_text(json.dumps(dict(material, ThinSurface=True)))
        self.assertIsNone(resolve(interleaved)['distance'])

    def test_scene_overrides_and_fallback_do_not_alias(self):
        material = dict(self.material, Roughness=.1, TransmissionFactor=1.,
                        VolumeAttenuationDistance=.75, VolumeAttenuationColor=[.5, .2, .1])
        (self.overrides / self.name).write_text(json.dumps(material))
        positions = [(0,0,0), (0,1,0), (1,0,0), (0,0,1)]
        flat = b''.join(struct.pack('<3f20x', *positions[i])
                        for i in [0,1,2, 0,2,3, 0,3,1, 1,3,2])
        (self.root / '1.bin').write_bytes(flat)
        (self.root / '2.bin').write_bytes(flat[:96])
        items = [dict(material=dict(source_material=['Shape','coating']), geometry=i)
                 for i in (1,2)]
        items.append(dict(material=dict(texture=0, data_maps=[None, 0, None])))
        frame = dict(objects=items, images=[dict(id=37)])
        import_scene(frame, self.root, self.scene)
        self.assertEqual(len(frame['images']), 2)
        restored = self.root / f"{items[0]['geometry']}.bin"
        self.assertEqual(struct.unpack_from('<2f', restored.read_bytes(), 24), (0.,1.))
        self.assertEqual((self.root / '1.bin').read_bytes(), flat)
        self.assertEqual(frame['images'][1]['id'], 37)
        self.assertEqual(items[2]['material']['data_maps'], [None, 1, None])
        self.assertEqual(items[2]['material']['texture'], 1)
        staging = self.root / "stage"
        staging.mkdir()
        for name in ("1.bin", "2.bin", "1.rgba", "2.bc7", "3.rgba", "environment.f32"):
            (staging / name).touch()
        live = dict(images=[dict(id=2, bc7_levels=1), dict(id=3)], objects=[dict(geometry=2)])
        self.assertEqual({p.name for p in package_files(staging, live)},
                         {"2.bin", "2.bc7", "3.rgba", "environment.f32"})
        closed, sheet = (p['material'] for p in items[:2])
        self.assertEqual(closed['spec_gloss'], material['SpecularColor'])
        self.assertEqual(closed['data_maps'], [None]*3)
        self.assertEqual(closed['rough'], .1)
        self.assertEqual(closed['distance'], .75)
        self.assertTrue(closed['front_emission_only'])
        self.assertNotIn('front_emission_only', items[2]['material'])
        self.assertEqual(closed['rtxpt']['dominant'], 'Transmission')
        self.assertEqual(closed['emission'], [0., 1., 0.])
        self.assertEqual(items[0]['emission_track'], 0)
        self.assertIsNone(sheet['attenuation'])
        self.assertEqual(sheet['thickness'], 0.)
        self.assertEqual(items[1]['thin_diffuse'], 0.)
