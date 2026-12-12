package xyz.xenondevs.tessera;

import javax.imageio.ImageIO;
import java.io.ByteArrayInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import static org.junit.jupiter.api.Assertions.*;

public final class RendererTest {
    private static final Path PACK = Path.of("native/tessera/tests/pack");

    @Test
    void directoryPack() throws Throwable {
        checkPack(new DirectoryPack(PACK.toFile()));
    }

    @Test
    void nioPack() throws Throwable {
        checkPack(new NioPack(PACK));
    }

    @Test
    void zipPack(@TempDir Path temp) throws Throwable {
        var zip = temp.resolve("pack.zip");
        try (var out = new ZipOutputStream(Files.newOutputStream(zip)); var files = Files.walk(PACK)) {
            for (var file : files.filter(Files::isRegularFile).toList()) {
                out.putNextEntry(new ZipEntry(PACK.relativize(file).toString().replace('\\', '/')));
                Files.copy(file, out);
                out.closeEntry();
            }
        }
        checkPack(new ZipPack(zip.toFile(), null));
    }

    private static void checkPack(ResourcePack pack) throws Throwable {
        var renderer = new TesseraRenderer(List.of(pack));
        var item = RenderRequest.item("test:layered", 32, 16);
        var block = RenderRequest.blockState("test:switch", 64);
        RenderResult.Pixels pixels;
        byte[] copy;
        try (renderer) {
            assertTrue(renderer.render(List.of()).isEmpty(), "empty batch");
            var results = renderer.render(List.of(
                item, block.properties("on=invalid"), item.format(RenderRequest.Format.PNG),
                RenderRequest.model("test:cube", 64), block.properties("on=false")
            ));
            assertTrue(results.size() == 5, "batch size");
            pixels = (RenderResult.Pixels) results.get(0);
            copy = pixels.rgba().clone();
            assertTrue(pixels.width() == 32 && pixels.height() == 16 && copy.length == 32 * 16 * 4, "RGBA dimensions");
            assertTrue(results.get(1) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.NO_VARIANT, "variant");
            var png = (RenderResult.Png) results.get(2);
            assertTrue(new RenderResult.Bounds(8, 23, 0, 15).equals(pixels.bounds()), "item bounds " + pixels.bounds());
            assertTrue(pixels.bounds().equals(png.bounds()), "PNG bounds");
            var decoded = ImageIO.read(new ByteArrayInputStream(png.png()));
            assertTrue(decoded.getWidth() == 32 && decoded.getHeight() == 16, "PNG dimensions");
            assertTrue(decoded.getRGB(23, 0) == 0xff007f00, "layer blending");
            var bytes = java.nio.ByteBuffer.wrap(copy);
            for (int y = 0; y < 16; y++)
                for (int x = 0; x < 32; x++)
                    assertTrue(Integer.rotateRight(bytes.getInt(), 8) == decoded.getRGB(x, y), "PNG pixel mismatch");

            var cube = (RenderResult.Pixels) results.get(3);
            var off = (RenderResult.Pixels) results.get(4);
            assertNotNull(cube.bounds());
            assertArrayEquals(cube.rgba(), off.rgba(), "block model");
            var mixed = renderer.render(List.of(
                RenderRequest.item("test:empty", 16), RenderRequest.item("test:missing", 16),
                RenderRequest.model("test:cube", 0), RenderRequest.item("test:dispatch", 32).nativeResolution(),
                RenderRequest.item("test:composite", 32, 16)
            ));
            assertTrue(mixed.get(0) instanceof RenderResult.Empty, "empty item");
            assertTrue(mixed.get(1) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.NOT_PRIMED, "unprimed");
            assertTrue(mixed.get(2) instanceof RenderResult.Failure f && f.kind() == RenderResult.Failure.Kind.INVALID_REQUEST, "invalid dimensions");
            var nativeItem = (RenderResult.Pixels) mixed.get(3);
            assertTrue(nativeItem.width() == 2 && nativeItem.height() == 2, "native resolution");
            assertArrayEquals(((RenderResult.Pixels) mixed.get(4)).rgba(), copy, "composite after failed requests");
        }
        renderer.close();
        assertArrayEquals(copy, pixels.rgba(), "retained result");
        assertThrows(IllegalStateException.class, () -> renderer.render(List.of(item)));
    }
}
