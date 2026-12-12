import Foundation
import Metal
import simd

final class FoldedWitness {
    static let width = 110.93
    static let height = 157.72
    static let angle = 105.0
    static let field = 166.0
    static let shift = 8.0

    let image: any MTLTexture
    private let queue: any MTLCommandQueue
    private let state: any MTLComputePipelineState
    private let source: any MTLTexture
    private var viewpoint = SIMD4<Float>(0,260,350,0)

    init(source: any MTLTexture, side: Int) throws {
        guard side >= 320, side <= 4096, source.height.isMultiple(of: 2) else { throw LandscapeFailure.invalidFrame }
        self.source = source
        let device = source.device
        let library = try device.makeLibrary(source: Self.shader, options: nil)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: side, height: side, mipmapped: false)
        descriptor.storageMode = .shared
        descriptor.usage = .shaderWrite
        guard let function = library.makeFunction(name: "foldedEye"),
              let target = device.makeTexture(descriptor: descriptor),
              let queue = device.makeCommandQueue() else { throw LandscapeFailure.invalidFrame }
        image = target
        self.queue = queue
        state = try device.makeComputePipelineState(function: function)
    }

    func layout(_ phase: Double) -> String {
        let angle = Self.angle * .pi / 180
        let x = 62 * sin(phase)
        let y = 260 + 35 * sin(phase * 0.5)
        let z = 350 + 26 * sin(phase * 0.75)
        let eye = SIMD3(x,y,z)
        viewpoint = SIMD4(Float(x),Float(y),Float(z),Float(angle))
        let normal = simd_normalize(eye)
        let across = simd_normalize(simd_cross(SIMD3(0,1,0),normal))
        let up = simd_cross(normal,across)
        for sign in [-1.0,1.0] {
            let edge = Self.width * 0.5 * sign
            let reach = Self.height * 0.5
            for corner in [SIMD3(edge,0,reach),SIMD3(edge,0,0),SIMD3(edge,reach*sin(angle),reach*cos(angle))] {
                let ray = corner - eye
                let scale = -simd_length(eye) / simd_dot(normal,ray)
                let px = scale * simd_dot(across,ray)
                let py = scale * simd_dot(up,ray)
                precondition(max(abs(px),abs(py - Self.shift)) < Self.field / 2)
            }
        }
        return """
        {"config":{"mode":"duo","widthMm":\(Self.width),"heightMm":\(Self.height),"hinge":0.5,"angle":\(Self.angle),
         "eyeX":\(x),"eyeY":\(y),"eyeZ":\(z)},"size":{"width":\(source.width/2),"height":\(source.height/2),
         "top":\(source.height/17),"bottom":\(source.height*43/100)}}
        """
    }

    func capture() throws {
        guard let command = queue.makeCommandBuffer(), let encoder = command.makeComputeCommandEncoder() else {
            throw LandscapeFailure.invalidFrame
        }
        encoder.setComputePipelineState(state)
        encoder.setTexture(source, index: 0)
        encoder.setTexture(image, index: 1)
        encoder.setBytes(&viewpoint, length: MemoryLayout<SIMD4<Float>>.stride, index: 0)
        encoder.dispatchThreads(MTLSize(width: image.width, height: image.height, depth: 1),
                                threadsPerThreadgroup: MTLSize(width: 16, height: 16, depth: 1))
        encoder.endEncoding()
        command.commit()
        command.waitUntilCompleted()
        if let error = command.error { throw error }
    }

    private static let shader = """
    #include <metal_stdlib>
    using namespace metal;
    kernel void foldedEye(texture2d<half,access::sample> panels [[texture(0)]],
                          texture2d<half,access::write> target [[texture(1)]],
                          constant float4& pose [[buffer(0)]],
                          uint2 coord [[thread_position_in_grid]]) {
        constexpr sampler linearSampler(coord::normalized, address::clamp_to_edge,filter::linear);
        float3 eye=pose.xyz;
        float3 normal=normalize(eye);
        float3 across=normalize(cross(float3(0,1,0),normal));
        float3 up=cross(normal,across);
        const float2 glass=float2(\(width),\(height));
        const float span=\(field);
        const float2 center=float2(0,\(shift));
        float2 st=(float2(coord)+.5f)/float2(target.get_width(),target.get_height());
        float2 plane=(st-.5f)*float2(span,-span)+center;
        float3 ray=plane.x*across+plane.y*up-eye;
        float3 face=float3(0,-cos(pose.w),sin(pose.w));
        float u=-dot(eye,face)/dot(ray,face);
        float3 hit=eye+ray*u;
        float mm=hit.y/face.z;
        if(mm<0.f){
            hit=eye-ray*eye.y/ray.y;
            mm=-hit.z;
        }
        float2 surface=float2(hit.x,-mm);
        float2 edge=abs(surface)-glass*.5f;
        float distance=max(edge.x,edge.y);
        float3 matte=mix(float3(.008,.013,.024),float3(.0008,.0018,.005),length(st-.5f)*1.28f);
        float3 lip=mix(float3(.005,.009,.013),float3(.097,.12,.145),smoothstep(.83f,1.16f,distance));
        float3 backdrop=mix(lip,matte,smoothstep(1.13f,1.34f,distance));
        float3 color=float3(panels.sample(linearSampler,surface/glass+.5f).rgb);
        color=mix(color,backdrop,smoothstep(-.07f,.07f,distance));
        target.write(half4(half3(color),half(1.f)),coord);
    }
    """
}
