import { BufferAttribute, BufferGeometry, DoubleSide, Mesh, ShaderMaterial, Vector4 } from 'three';
import { artwork } from './artwork.js';
import { scenery } from './scenery.js';

const tools={BufferAttribute,BufferGeometry,DoubleSide,Mesh,ShaderMaterial,Vector4,scenery};

export const pedestrians=(kit,city,street)=>artwork.promenade(tools,kit,city,street);
