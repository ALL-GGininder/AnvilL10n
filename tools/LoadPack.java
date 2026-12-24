import java.io.File;
import java.io.PrintStream;
import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;

/**
 * 直接呼叫遊戲讀取資源包與語言檔的程式，印出每個鍵顯示什麼，以及遊戲認為成品相不相容。由 check_pack.py 執行。
 *
 * 參數：成品、要查的鍵（每行一個的檔案）、七個類別的名稱、讀取自己版本的方法、啟動的類別與方法、其他要一起載入的 zip（由下往上）。
 * 每個版本的方法名稱不同，所以都用參數與回傳的型別找。
 */
public class LoadPack {
    static Class<?> language, manager, zip, packType, pack, compatibility, constants;

    static Object plain(Class<?> type, String text) throws Exception {
        Constructor<?> make = type.getDeclaredConstructors()[0];
        make.setAccessible(true);
        Object[] values = new Object[make.getParameterCount()];
        for (int i = 0; i < values.length; i++) {
            Class<?> t = make.getParameterTypes()[i];
            values[i] = t == String.class ? text : t == Optional.class ? Optional.empty() : t == boolean.class ? false
                : t.isEnum() ? t.getEnumConstants()[0] : null;
        }
        return make.newInstance(values);
    }

    /** 1.20.2 起，開啟 zip 要先經過一個「來源」。另一個收檔案的內部類別不是，它沒有開啟資源包的方法。 */
    static Object supplier(File file) throws Exception {
        for (Class<?> inner : zip.getDeclaredClasses())
            for (Constructor<?> make : inner.getDeclaredConstructors())
                if (Arrays.equals(make.getParameterTypes(), new Class<?>[] {File.class}) && opener(inner) != null) {
                    make.setAccessible(true);
                    return make.newInstance(file);
                }
        return null;
    }

    static Method opener(Class<?> source) {
        for (Method m : source.getDeclaredMethods())
            if (m.getParameterCount() == 1 && !m.isSynthetic() && m.getReturnType().isAssignableFrom(zip) && m.getReturnType().isInterface()) return m;
        return null;
    }

    static Object open(File file) throws Exception {
        for (Constructor<?> make : zip.getConstructors())
            if (Arrays.equals(make.getParameterTypes(), new Class<?>[] {String.class, File.class, boolean.class}))
                return make.newInstance(file.getName(), file, false);
        Object source = supplier(file);
        Method open = opener(source.getClass());
        open.setAccessible(true);
        return open.invoke(source, plain(open.getParameterTypes()[0], file.getName()));
    }

    static Object compatible(File file, Object client) throws Exception {
        for (Method m : pack.getDeclaredMethods()) {
            Class<?>[] t = m.getParameterTypes();
            if (!Modifier.isStatic(m.getModifiers()) || m.getReturnType() != pack) continue;
            Object made;
            if (t.length == 4) made = m.invoke(null, plain(t[0], "x"), supplier(file), client, plain(t[3], null));
            else if (t.length == 7 && t[4] == packType) {
                Object source = Proxy.newProxyInstance(LoadPack.class.getClassLoader(), new Class<?>[] {t[3]}, (o, q, g) -> open(file));
                made = m.invoke(null, "x", null, false, source, client, t[5].getEnumConstants()[0], null);
            } else continue;
            if (made == null) return "讀不了";
            for (Method get : pack.getDeclaredMethods())
                if (get.getReturnType() == compatibility && get.getParameterCount() == 0) {
                    // 1.21.9 起多了一種「看不懂」，但「相容」一直是最後一個。
                    int answer = ((Enum<?>) get.invoke(made)).ordinal();
                    return answer == compatibility.getEnumConstants().length - 1 ? "yes" : answer;
                }
        }
        return "找不到判斷的方法";
    }

    public static void main(String[] args) throws Exception {
        PrintStream out = new PrintStream(System.out, true, "UTF-8");
        language = Class.forName(args[2]);
        manager = Class.forName(args[3]);
        zip = Class.forName(args[4]);
        packType = Class.forName(args[5]);
        pack = Class.forName(args[6]);
        compatibility = Class.forName(args[7]);
        constants = Class.forName(args[8]);
        // 遊戲啟動時會先讀自己的版本。
        constants.getMethod(args[9]).invoke(null);
        // 新版判斷相容時要先準備好遊戲的登錄表；「-」是不需要。
        if (!args[10].equals("-")) Class.forName(args[10]).getMethod(args[11]).invoke(null);
        Object client = packType.getEnumConstants()[0];
        out.println("compatibility\t" + compatible(new File(args[0]), client));
        List<Object> packs = new ArrayList<>();
        for (int i = 12; i < args.length; i++) packs.add(open(new File(args[i])));
        packs.add(open(new File(args[0])));
        Object loaded = null, resources = manager.getConstructors()[0].newInstance(client, packs);
        for (Method m : language.getMethods())
            if (Modifier.isStatic(m.getModifiers()) && m.getParameterCount() == 3 && m.getReturnType() == language)
                loaded = m.invoke(null, resources, List.of("en_us", "zh_tw"), false);
        for (Method m : language.getMethods())
            if (!Modifier.isStatic(m.getModifiers()) && m.getReturnType() == String.class && Arrays.equals(m.getParameterTypes(), new Class<?>[] {String.class, String.class}))
                for (String key : Files.readAllLines(Path.of(args[1])))
                    out.println("key\t" + key + "\t" + ((String) m.invoke(loaded, key, "〈沒有〉")).replace("\n", "\\n"));
    }
}
