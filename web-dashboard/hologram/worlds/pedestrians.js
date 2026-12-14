import { BufferGeometry, Color, DoubleSide, Float32BufferAttribute, InstancedBufferAttribute, InstancedMesh, ShaderMaterial, Vector4 } from 'three';
import { artwork } from './artwork.js';

const tools={BufferGeometry,Color,DoubleSide,Float32BufferAttribute,InstancedBufferAttribute,InstancedMesh,ShaderMaterial,Vector4};

export const pedestrians=(kit,city,street)=>artwork.promenade(tools,kit,city,street);
