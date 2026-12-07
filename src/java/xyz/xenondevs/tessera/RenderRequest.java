package xyz.xenondevs.tessera;

import org.jspecify.annotations.Nullable;

/**
 * A request to render in Tessera
 */
public sealed interface RenderRequest {
    
    /**
     * Create a new item render request with the given id, rendered at size x size
     */
    static Item item(String id, int size) {
        return item(id, size, size);
    }
    
    /**
     * Create a new item render request with the given id, rendered at width x height
     */
    static Item item(String id, int width, int height) {
        return new Item(id, width, height, Format.RGBA, Framing.GUI, Camera.GUI, FlatResolution.REQUESTED);
    }
    
    /**
     * Create a new model render request with the given id, rendered at size x size
     */
    static Model model(String id, int size) {
        return model(id, size, size);
    }
    
    /**
     * Create a new model render request with the given id, rendered at width x height
     */
    static Model model(String id, int width, int height) {
        return new Model(id, width, height, Format.RGBA, Framing.GUI, Camera.GUI);
    }
    
    /**
     * Create a new block state render request with the given id, rendered at size x size
     */
    static BlockState blockState(String id, int size) {
        return blockState(id, size, size);
    }
    
    /**
     * Create a new block state render request with the given id, rendered at width x height
     */
    static BlockState blockState(String id, int width, int height) {
        return new BlockState(id, null, width, height, Format.RGBA, Framing.GUI, Camera.GUI);
    }
    
    /**
     * the namespaced id of the thing to be rendered
     */
    String id();
    
    /**
     * the width of the final output image
     */
    int width();
    
    /**
     * the height of the final output image
     */
    int height();
    
    /**
     * the {@link Format} of the output
     */
    Format format();
    
    /**
     * the {@link Framing} of the output
     */
    Framing framing();
    
    /**
     * the {@link Camera} used to view the render
     */
    Camera camera();
    
    /**
     * Sets the output {@link Format} of the render
     */
    RenderRequest format(Format format);
    
    /**
     * Sets the output {@link Framing} of the render, only applies if the item is not 2d
     */
    RenderRequest framing(Framing framing);
    
    /**
     * Sets the {@link Camera} of the render
     */
    RenderRequest camera(Camera camera);
    
    /**
     * Zoomed in/out and centered so geometry spans the image
     */
    RenderRequest fit();
    
    /**
     * Zoomed in/out and centered so geometry spans the image (minus margins)
     *
     * @param margin Fraction of the size left free on each side
     */
    RenderRequest fit(float margin);
    
    /**
     * An item {@link RenderRequest}
     *
     * @param id             the namespaced id of the item
     * @param width          the width of the final output image (unless the item is 2d and {@link flatResolution} is {@link FlatResolution#NATIVE})
     * @param height         the height of the final output image (unless the item is 2d and {@link flatResolution} is {@link FlatResolution#NATIVE})
     * @param format         the {@link Format} of the output
     * @param framing        the {@link Framing} of the output
     * @param camera         the {@link Camera} used to view the render
     * @param flatResolution if the image is 2d, leave the render at the largest layer's res
     */
    record Item(String id, int width, int height, Format format, Framing framing, Camera camera,
                FlatResolution flatResolution) implements RenderRequest {
        
        @Override
        public Item format(Format format) {
            return new Item(id, width, height, format, framing, camera, flatResolution);
        }
        
        @Override
        public Item framing(Framing framing) {
            return new Item(id, width, height, format, framing, camera, flatResolution);
        }
        
        @Override
        public Item camera(Camera camera) {
            return new Item(id, width, height, format, framing, camera, flatResolution);
        }
        
        /**
         * Zoomed in/out and centered so geometry spans the image, only applies if the item is not 2d
         */
        @Override
        public Item fit() {
            return fit(0);
        }
        
        /**
         * Zoomed in/out and centered so geometry spans the image (minus margins), only applies if the item is not 2d
         *
         * @param margin Fraction of the size left free on each side
         */
        @Override
        public Item fit(float margin) {
            return framing(new Framing.Fit(margin));
        }
        
        /**
         * If the image is 2d, leave the render at the largest layer's res
         */
        public Item nativeResolution() {
            return new Item(id, width, height, format, framing, camera, FlatResolution.NATIVE);
        }
        
    }
    
    /**
     * A model {@link RenderRequest}
     *
     * @param id      the namespaced id of the model
     * @param width   the width of the final output image
     * @param height  the height of the final output image
     * @param format  the {@link Format} of the output
     * @param framing the {@link Framing} of the output
     * @param camera  the {@link Camera} used to view the render
     */
    record Model(String id, int width, int height, Format format, Framing framing, Camera camera) implements RenderRequest {
        
        @Override
        public Model format(Format format) {
            return new Model(id, width, height, format, framing, camera);
        }
        
        @Override
        public Model framing(Framing framing) {
            return new Model(id, width, height, format, framing, camera);
        }
        
        @Override
        public Model camera(Camera camera) {
            return new Model(id, width, height, format, framing, camera);
        }
        
        @Override
        public Model fit() {
            return fit(0);
        }
        
        @Override
        public Model fit(float margin) {
            return framing(new Framing.Fit(margin));
        }
        
    }
    
    /**
     * A block state {@link RenderRequest}
     *
     * @param id         the namespaced id of the block
     * @param properties the properties of the block state to be rendered
     * @param width      the width of the final output image
     * @param height     the height of the final output image
     * @param format     the {@link Format} of the output
     * @param framing    the {@link Framing} of the output
     * @param camera     the {@link Camera} used to view the render
     */
    record BlockState(String id, @Nullable String properties, int width, int height, Format format,
                      Framing framing, Camera camera) implements RenderRequest {
        
        /**
         * Sets the state properties of the state to be rendered
         */
        public BlockState properties(@Nullable String properties) {
            return new BlockState(id, properties, width, height, format, framing, camera);
        }
        
        @Override
        public BlockState format(Format format) {
            return new BlockState(id, properties, width, height, format, framing, camera);
        }
        
        @Override
        public BlockState framing(Framing framing) {
            return new BlockState(id, properties, width, height, format, framing, camera);
        }
        
        @Override
        public BlockState camera(Camera camera) {
            return new BlockState(id, properties, width, height, format, framing, camera);
        }
        
        @Override
        public BlockState fit() {
            return fit(0);
        }
        
        @Override
        public BlockState fit(float margin) {
            return framing(new Framing.Fit(margin));
        }
        
    }
    
    /**
     * Describes how the render is viewed
     */
    sealed interface Camera {
        
        Gui GUI = new Gui();
        
        /**
         * Default Minecraft block GUI isometric view.
         */
        Custom ISOMETRIC = custom(225f, 30f, 0f, 0.625f);
        
        /**
         * Uses a model's transform for the given {@link DisplayContext}.
         */
        static Display display(DisplayContext context) {
            return new Display(context);
        }
        
        /**
         * Creates a custom ortho camera centered on {@code (0.5, 0.5, 0.5)} with default zoom {@code 0.625}.
         */
        static Custom custom(float yaw, float pitch) {
            return custom(yaw, pitch, 0f, 0.625f);
        }
        
        /**
         * Creates a custom ortho camera centered on {@code (0.5, 0.5, 0.5)}.
         */
        static Custom custom(float yaw, float pitch, float zoom) {
            return custom(yaw, pitch, 0f, zoom);
        }
        
        /**
         * Creates a custom ortho camera centered on {@code (0.5, 0.5, 0.5)}.
         */
        static Custom custom(float yaw, float pitch, float roll, float zoom) {
            return new Custom(yaw, pitch, roll, zoom, 0.5f, 0.5f, 0.5f);
        }
        
        /**
         * Creates a custom ortho camera centered on the given target point.
         */
        static Custom custom(float yaw, float pitch, float roll, float zoom, float targetX, float targetY, float targetZ) {
            return new Custom(yaw, pitch, roll, zoom, targetX, targetY, targetZ);
        }
        
        /**
         * Creates a camera at {@code from} looking at {@code target} with up vector {@code (0, 1, 0)}.
         */
        static Custom lookAt(
            float fromX, float fromY, float fromZ,
            float targetX, float targetY, float targetZ,
            float zoom
        ) {
            return lookAt(fromX, fromY, fromZ, targetX, targetY, targetZ, 0f, 1f, 0f, zoom);
        }
        
        /**
         * Creates a camera at {@code from} looking at {@code target} with the given up vector.
         */
        static Custom lookAt(
            float fromX, float fromY, float fromZ,
            float targetX, float targetY, float targetZ,
            float upX, float upY, float upZ,
            float zoom
        ) {
            double dx = fromX - targetX;
            double dy = fromY - targetY;
            double dz = fromZ - targetZ;
            double lenSq = dx * dx + dy * dy + dz * dz;
            double bx, by, bz;
            if (lenSq > 1e-12) {
                double inv = 1.0 / Math.sqrt(lenSq);
                bx = dx * inv;
                by = dy * inv;
                bz = dz * inv;
            } else {
                bx = 0.0;
                by = 0.0;
                bz = 1.0;
            }
            
            double rx = upY * bz - upZ * by;
            double ry = upZ * bx - upX * bz;
            double rz = upX * by - upY * bx;
            double rLenSq = rx * rx + ry * ry + rz * rz;
            if (rLenSq <= 1e-12) {
                double fx = 0.0;
                double fy = Math.abs(by) > 0.9 ? 0.0 : 1.0;
                double fz = Math.abs(by) > 0.9 ? 1.0 : 0.0;
                rx = fy * bz - fz * by;
                ry = fz * bx - fx * bz;
                rz = fx * by - fy * bx;
                rLenSq = rx * rx + ry * ry + rz * rz;
            }
            double rInv = 1.0 / Math.sqrt(rLenSq);
            rx *= rInv;
            ry *= rInv;
            rz *= rInv;
            
            double ux = by * rz - bz * ry;
            double uy = bz * rx - bx * rz;
            
            double clampedBy = Math.max(-1.0, Math.min(1.0, by));
            float pitch = (float) Math.toDegrees(Math.asin(clampedBy));
            float yaw;
            float roll;
            if (Math.abs(by) < 0.999999) {
                yaw = (float) Math.toDegrees(Math.atan2(-bx, bz));
                roll = (float) Math.toDegrees(Math.atan2(-ry, uy));
            } else {
                yaw = 0f;
                roll = (float) Math.toDegrees(Math.atan2(ux, rx));
            }
            return new Custom(yaw, pitch, roll, zoom, targetX, targetY, targetZ);
        }
        
        /**
         * Model's GUI display transform
         */
        record Gui() implements Camera {
        }
        
        /**
         * Model's transform for a specific {@link DisplayContext}.
         */
        record Display(DisplayContext context) implements Camera {
        }
        
        /**
         * Custom ortho camera angle and target.
         *
         * @param yaw     rotation around the vertical (Y) axis in degrees
         * @param pitch   elevation/tilt around the horizontal (X) axis in degrees (positive looks down from above)
         * @param roll    roll around the viewing (Z) axis in degrees
         * @param zoom    uniform zoom factor ({@code 1.0} = 1 block spans the shorter viewport dimension)
         * @param targetX world-space target X coordinate centered in the viewport
         * @param targetY world-space target Y coordinate centered in the viewport
         * @param targetZ world-space target Z coordinate centered in the viewport
         */
        record Custom(float yaw, float pitch, float roll, float zoom,
                      float targetX, float targetY, float targetZ) implements Camera {
            
            public Custom {
                if (!Float.isFinite(zoom) || zoom <= 0f)
                    throw new IllegalArgumentException("Camera zoom must be finite and positive, was " + zoom);
                if (!Float.isFinite(yaw) || !Float.isFinite(pitch) || !Float.isFinite(roll)
                    || !Float.isFinite(targetX) || !Float.isFinite(targetY) || !Float.isFinite(targetZ))
                    throw new IllegalArgumentException("Camera parameters must be finite");
            }
            
            /**
             * Returns a copy of this camera centered on the given world-space target point.
             */
            public Custom target(float x, float y, float z) {
                return new Custom(yaw, pitch, roll, zoom, x, y, z);
            }
            
        }
        
    }
    
    /**
     * Minecraft model display contexts
     */
    enum DisplayContext {
        THIRDPERSON_LEFTHAND,
        THIRDPERSON_RIGHTHAND,
        FIRSTPERSON_LEFTHAND,
        FIRSTPERSON_RIGHTHAND,
        HEAD,
        GUI,
        GROUND,
        FIXED,
        ON_SHELF
    }
    
    /**
     * Describes how the final render should be framed in the output
     */
    sealed interface Framing {
        
        Gui GUI = new Gui();
        
        /**
         * Inventory slot framing
         */
        record Gui() implements Framing {
        }
        
        /**
         * Zoomed in/out and centered until so geometry spans the image (minus margins)
         *
         * @param margin Fraction of the size left free on each side
         */
        record Fit(float margin) implements Framing {
            
            public Fit {
                // also rejects NaN
                if (!(margin < 0.5f))
                    throw new IllegalArgumentException("Margin must be below 0.5, was " + margin);
            }
            
        }
        
    }
    
    /**
     * Output res of 2d texture items
     */
    enum FlatResolution {
        /**
         * Scaled to requested size
         */
        REQUESTED,
        /**
         * Left at res of largest layer
         */
        NATIVE
    }
    
    enum Format {
        /**
         * Raw pixels data, successful result is {@link RenderResult.Pixels}.
         */
        RGBA,
        /**
         * An encoded PNG, successful result is {@link RenderResult.Png}.
         */
        PNG
    }
    
}
