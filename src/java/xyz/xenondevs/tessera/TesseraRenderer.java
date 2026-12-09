package xyz.xenondevs.tessera;

import org.jspecify.annotations.Nullable;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.StructLayout;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.locks.ReentrantReadWriteLock;

import static java.lang.foreign.ValueLayout.ADDRESS;
import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static java.lang.foreign.ValueLayout.JAVA_FLOAT;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;
import static xyz.xenondevs.tessera.TesseraNative.CREATE_RENDERER;
import static xyz.xenondevs.tessera.TesseraNative.DESTROY_RENDERER;
import static xyz.xenondevs.tessera.TesseraNative.LINKER;
import static xyz.xenondevs.tessera.TesseraNative.RENDER;

public class TesseraRenderer implements AutoCloseable {
    
    private static final StructLayout REQUEST = MemoryLayout.structLayout(
        ADDRESS.withName("id"),
        JAVA_LONG.withName("idLen"),
        ADDRESS.withName("props"),
        JAVA_LONG.withName("propsLen"),
        JAVA_INT.withName("width"),
        JAVA_INT.withName("height"),
        JAVA_FLOAT.withName("margin"),
        JAVA_FLOAT.withName("camYaw"),
        JAVA_FLOAT.withName("camPitch"),
        JAVA_FLOAT.withName("camRoll"),
        JAVA_FLOAT.withName("camZoom"),
        JAVA_FLOAT.withName("camTargetX"),
        JAVA_FLOAT.withName("camTargetY"),
        JAVA_FLOAT.withName("camTargetZ"),
        JAVA_BYTE.withName("kind"),
        JAVA_BYTE.withName("framing"),
        JAVA_BYTE.withName("encode"),
        JAVA_BYTE.withName("flat"),
        JAVA_BYTE.withName("camera"),
        JAVA_BYTE.withName("displayContext"),
        MemoryLayout.paddingLayout(2)
    );
    
    private static final long
        ID = requestOffset("id"), ID_LEN = requestOffset("idLen"), PROPS = requestOffset("props"), PROPS_LEN = requestOffset("propsLen"),
        WIDTH = requestOffset("width"), HEIGHT = requestOffset("height"), MARGIN = requestOffset("margin"),
        CAM_YAW = requestOffset("camYaw"), CAM_PITCH = requestOffset("camPitch"), CAM_ROLL = requestOffset("camRoll"),
        CAM_ZOOM = requestOffset("camZoom"), CAM_TARGET_X = requestOffset("camTargetX"),
        CAM_TARGET_Y = requestOffset("camTargetY"), CAM_TARGET_Z = requestOffset("camTargetZ"),
        KIND = requestOffset("kind"), FRAMING = requestOffset("framing"), ENCODE = requestOffset("encode"),
        FLAT = requestOffset("flat"), CAMERA = requestOffset("camera"), DISPLAY_CONTEXT = requestOffset("displayContext");
    private static final byte KIND_ITEM = 0, KIND_MODEL = 1, KIND_BLOCK_STATE = 2;
    private static final byte FRAMING_GUI = 0, FRAMING_FIT = 1;
    private static final byte FLAT_REQUESTED = 0, FLAT_NATIVE = 1;
    private static final byte CAMERA_GUI = 0, CAMERA_DISPLAY = 1, CAMERA_CUSTOM = 2;
    
    private static final int STATUS_OK = 0, STATUS_EMPTY = 1, STATUS_INVALID_REQUEST = 2, STATUS_NO_VARIANT = 3, STATUS_NOT_PRIMED = 4;
    
    private static final FunctionDescriptor RESULT_DESCRIPTOR = FunctionDescriptor.of(
        JAVA_INT, JAVA_LONG, JAVA_INT, ADDRESS, JAVA_LONG, JAVA_INT, JAVA_INT, ADDRESS, ADDRESS
    );
    private static final StructLayout BOUNDS = MemoryLayout.structLayout(
        JAVA_INT.withName("minX"), JAVA_INT.withName("maxX"), JAVA_INT.withName("minY"), JAVA_INT.withName("maxY")
    );
    private static final MethodHandle ON_RESULT;
    
    static {
        try {
            ON_RESULT = MethodHandles.lookup().findVirtual(
                Batch.class,
                "onResult",
                MethodType.methodType(
                    int.class, long.class, int.class, MemorySegment.class,
                    long.class, int.class, int.class, MemorySegment.class, MemorySegment.class
                )
            );
        } catch (NoSuchMethodException | IllegalAccessException ex) {
            throw new ExceptionInInitializerError(ex);
        }
    }
    
    private final AtomicBoolean closed = new AtomicBoolean();
    private final ReentrantReadWriteLock lock = new ReentrantReadWriteLock();
    private final List<ResourcePack> packs;
    private final MemorySegment handle;
    
    public TesseraRenderer(List<ResourcePack> packs) throws Throwable {
        if (packs.isEmpty())
            throw new IllegalArgumentException("At least one resource pack is required");
        
        this.packs = List.copyOf(packs);
        try (var scratch = Arena.ofConfined()) {
            var array = scratch.allocate(ADDRESS, this.packs.size());
            for (int i = 0; i < this.packs.size(); ++i) {
                array.setAtIndex(ADDRESS, i, this.packs.get(i).handle());
            }
            
            var marked = 0;
            try {
                for (var pack : this.packs) {
                    pack.markOwned();
                    ++marked;
                }
            } catch (IllegalStateException ex) {
                for (int i = 0; i < marked; ++i) {
                    this.packs.get(i).unmarkOwned();
                }
                throw ex;
            }
            handle = (MemorySegment) CREATE_RENDERER.invokeExact(array, (long) this.packs.size());
        }
        if (handle.equals(MemorySegment.NULL)) {
            var message = TesseraNative.lastError();
            rethrowPackErrors(false);
            closePacks();
            throw new IllegalStateException(message);
        }
        rethrowPackErrors(true);
    }
    
    public List<RenderResult> render(List<? extends RenderRequest> requests) throws Throwable {
        if (requests.isEmpty()) {
            if (closed.get())
                throw new IllegalStateException("Renderer is closed");
            return List.of();
        }
        
        var batch = new Batch(requests);
        int status;
        var readLock = lock.readLock();
        readLock.lock();
        try {
            if (closed.get())
                throw new IllegalStateException("Renderer is closed");
            try (var arena = Arena.ofConfined()) {
                var array = arena.allocate(REQUEST, requests.size());
                for (int i = 0; i < requests.size(); ++i) {
                    write(array.asSlice(i * REQUEST.byteSize(), REQUEST), requests.get(i), arena);
                }
                var onResult = LINKER.upcallStub(ON_RESULT.bindTo(batch), RESULT_DESCRIPTOR, arena);
                status = (int) RENDER.invokeExact(handle, array, (long) requests.size(), onResult);
            }
        } finally {
            readLock.unlock();
        }
        
        rethrowPackErrors(false);
        switch (status) {
            case 0 -> {
            }
            case 1 -> throw batch.failure != null
                ? batch.failure
                : new IllegalStateException("An unknown error occurred during rendering");
            default -> throw new IllegalStateException(TesseraNative.lastError());
        }
        return List.of(batch.results);
    }
    
    private static void write(MemorySegment el, RenderRequest request, Arena arena) {
        var id = arena.allocateFrom(request.id());
        el.set(ADDRESS, ID, id);
        el.set(JAVA_LONG, ID_LEN, id.byteSize() - 1); // appended \0
        el.set(JAVA_INT, WIDTH, request.width());
        el.set(JAVA_INT, HEIGHT, request.height());
        el.set(JAVA_BYTE, ENCODE, switch (request.format()) {
            case RGBA -> (byte) 0;
            case PNG -> (byte) 1;
        });
        switch (request.framing()) {
            case RenderRequest.Framing.Gui() -> el.set(JAVA_BYTE, FRAMING, FRAMING_GUI);
            case RenderRequest.Framing.Fit(var margin) -> {
                el.set(JAVA_BYTE, FRAMING, FRAMING_FIT);
                el.set(JAVA_FLOAT, MARGIN, margin);
            }
        }
        switch (request.camera()) {
            case RenderRequest.Camera.Gui() -> el.set(JAVA_BYTE, CAMERA, CAMERA_GUI);
            case RenderRequest.Camera.Display(var ctx) -> {
                el.set(JAVA_BYTE, CAMERA, CAMERA_DISPLAY);
                el.set(JAVA_BYTE, DISPLAY_CONTEXT, (byte) ctx.ordinal());
            }
            case RenderRequest.Camera.Custom(var yaw, var pitch, var roll, var zoom, var tx, var ty, var tz) -> {
                el.set(JAVA_BYTE, CAMERA, CAMERA_CUSTOM);
                el.set(JAVA_FLOAT, CAM_YAW, yaw);
                el.set(JAVA_FLOAT, CAM_PITCH, pitch);
                el.set(JAVA_FLOAT, CAM_ROLL, roll);
                el.set(JAVA_FLOAT, CAM_ZOOM, zoom);
                el.set(JAVA_FLOAT, CAM_TARGET_X, tx);
                el.set(JAVA_FLOAT, CAM_TARGET_Y, ty);
                el.set(JAVA_FLOAT, CAM_TARGET_Z, tz);
            }
        }
        switch (request) {
            case RenderRequest.Item item -> {
                el.set(JAVA_BYTE, KIND, KIND_ITEM);
                el.set(JAVA_BYTE, FLAT, switch (item.flatResolution()) {
                    case REQUESTED -> FLAT_REQUESTED;
                    case NATIVE -> FLAT_NATIVE;
                });
            }
            case RenderRequest.Model _ -> el.set(JAVA_BYTE, KIND, KIND_MODEL);
            case RenderRequest.BlockState blockState -> {
                el.set(JAVA_BYTE, KIND, KIND_BLOCK_STATE);
                var properties = blockState.properties();
                if (properties != null) {
                    var props = arena.allocateFrom(properties);
                    el.set(ADDRESS, PROPS, props);
                    el.set(JAVA_LONG, PROPS_LEN, props.byteSize() - 1);
                }
            }
        }
    }
    
    private void rethrowPackErrors(boolean closeOnFailure) throws Throwable {
        for (var pack : packs) {
            var ex = pack.takeError();
            if (ex != null) {
                if (closeOnFailure) {
                    try {
                        close();
                    } catch (Throwable closeEx) {
                        ex.addSuppressed(closeEx);
                    }
                }
                throw ex;
            }
        }
    }
    
    private static long requestOffset(String field) {
        return REQUEST.byteOffset(MemoryLayout.PathElement.groupElement(field));
    }
    
    @Override
    public void close() {
        var writeLock = lock.writeLock();
        writeLock.lock();
        try {
            if (!closed.compareAndSet(false, true))
                return;
            try {
                DESTROY_RENDERER.invokeExact(handle);
            } catch (Throwable ex) {
                throw new AssertionError("Destroying the native renderer failed", ex);
            } finally {
                closePacks();
            }
        } finally {
            writeLock.unlock();
        }
    }
    
    private void closePacks() {
        packs.forEach(ResourcePack::closeOwned);
    }
    
    private static final class Batch {
        
        final List<? extends RenderRequest> requests;
        final RenderResult[] results;
        @Nullable Throwable failure;
        
        Batch(List<? extends RenderRequest> requests) {
            this.requests = requests;
            results = new RenderResult[requests.size()];
        }
        
        int onResult(
            long index, int status, MemorySegment image, long imageLen,
            int width, int height, MemorySegment bounds, MemorySegment error
        ) {
            try {
                switch (status) {
                    case STATUS_EMPTY -> {
                        results[(int) index] = new RenderResult.Empty();
                        return 0;
                    }
                    case STATUS_OK -> {
                        var data = image.reinterpret(imageLen).toArray(JAVA_BYTE);
                        results[(int) index] = switch (requests.get((int) index).format()) {
                            case RGBA -> new RenderResult.Pixels(data, width, height, readBounds(bounds));
                            case PNG -> new RenderResult.Png(data, readBounds(bounds));
                        };
                        return 0;
                    }
                    default -> {
                        var kind = switch (status) {
                            case STATUS_INVALID_REQUEST -> RenderResult.Failure.Kind.INVALID_REQUEST;
                            case STATUS_NO_VARIANT -> RenderResult.Failure.Kind.NO_VARIANT;
                            case STATUS_NOT_PRIMED -> RenderResult.Failure.Kind.NOT_PRIMED;
                            default -> throw new IllegalStateException("Unknown render status: " + status);
                        };
                        results[(int) index] = new RenderResult.Failure(kind, error.reinterpret(Long.MAX_VALUE).getString(0));
                        return 0;
                    }
                }
            } catch (Throwable ex) {
                // escaping an upcall would kill the JVM
                failure = ex;
                return 1;
            }
        }
        
        private static RenderResult.@Nullable Bounds readBounds(MemorySegment bounds) {
            if (bounds.equals(MemorySegment.NULL))
                return null;
            
            var sides = bounds.reinterpret(BOUNDS.byteSize()).toArray(JAVA_INT);
            return new RenderResult.Bounds(sides[0], sides[1], sides[2], sides[3]);
        }
        
    }
}
