import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.file.Path;

/**
 * JDK 22+ Panama Foreign Function & Memory (FFM) smoke test for `libordstate`.
 *
 * Usage:
 *   javac SmokeTest.java
 *   java --enable-native-access=ALL-UNNAMED SmokeTest /path/to/libordstate.so
 */
public final class SmokeTest {
    public static void main(String[] args) throws Throwable {
        if (args.length < 1) {
            throw new IllegalArgumentException("Expected path to libordstate shared library");
        }
        Path libPath = Path.of(args[0]).toAbsolutePath();
        Linker linker = Linker.nativeLinker();

        try (Arena arena = Arena.ofConfined()) {
            SymbolLookup lookup = SymbolLookup.libraryLookup(libPath, arena);

            MethodHandle abiMajor = linker.downcallHandle(
                    lookup.find("ordstate_abi_version_major").orElseThrow(),
                    FunctionDescriptor.of(ValueLayout.JAVA_INT));
            MethodHandle abiMinor = linker.downcallHandle(
                    lookup.find("ordstate_abi_version_minor").orElseThrow(),
                    FunctionDescriptor.of(ValueLayout.JAVA_INT));
            MethodHandle abiCaps = linker.downcallHandle(
                    lookup.find("ordstate_abi_capabilities").orElseThrow(),
                    FunctionDescriptor.of(ValueLayout.JAVA_LONG));

            int major = (int) abiMajor.invokeExact();
            int minor = (int) abiMinor.invokeExact();
            long caps = (long) abiCaps.invokeExact();

            if (major != 0 || minor != 1 || caps != 0L) {
                throw new AssertionError(
                        "Unexpected ABI version/caps: " + major + "." + minor + " caps=" + caps);
            }

            MethodHandle venueCreate = linker.downcallHandle(
                    lookup.find("ordstate_venue_create").orElseThrow(),
                    FunctionDescriptor.of(
                            ValueLayout.JAVA_INT,
                            ValueLayout.ADDRESS,
                            ValueLayout.ADDRESS,
                            ValueLayout.ADDRESS));
            MethodHandle venueFree = linker.downcallHandle(
                    lookup.find("ordstate_venue_free").orElseThrow(),
                    FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));

            // ordstate_config_t: 52 bytes, align 4 (struct_size @ 0, ..., hash_seed @ 36).
            MemorySegment cfg = arena.allocate(52, 4);
            cfg.set(ValueLayout.JAVA_INT, 0, 52);  // struct_size
            cfg.set(ValueLayout.JAVA_INT, 4, 8);   // max_orders
            cfg.set(ValueLayout.JAVA_INT, 8, 32);  // max_aliases
            cfg.set(ValueLayout.JAVA_INT, 12, 4);  // max_aliases_per_order
            cfg.set(ValueLayout.JAVA_INT, 16, 32); // max_ledger_entries
            cfg.set(ValueLayout.JAVA_INT, 20, 8);  // max_execs_per_order
            cfg.set(ValueLayout.JAVA_INT, 24, 32); // max_seen_reports
            cfg.set(ValueLayout.JAVA_BYTE, 36, (byte) 0x42); // hash_seed[0]

            MemorySegment handleOut = arena.allocate(ValueLayout.ADDRESS);
            int status = (int) venueCreate.invokeExact(cfg, handleOut, MemorySegment.NULL);
            if (status != 0) {
                throw new AssertionError("ordstate_venue_create failed with status=" + status);
            }
            MemorySegment handle = handleOut.get(ValueLayout.ADDRESS, 0);
            if (handle.equals(MemorySegment.NULL)) {
                throw new AssertionError("ordstate_venue_create returned NULL handle");
            }
            venueFree.invokeExact(handle);
        }
    }
}
