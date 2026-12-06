import zipfile, xml.etree.ElementTree as ET, sys

path = sys.argv[1] if len(sys.argv) > 1 else 'out/test.epub'
z = zipfile.ZipFile(path)
for n in z.namelist():
    print(n, z.getinfo(n).file_size)
print('--- chapter 1 ---')
print(z.read('OEBPS/Text/chapter_0001.xhtml').decode('utf-8'))
print('--- chapter 2 ---')
print(z.read('OEBPS/Text/chapter_0002.xhtml').decode('utf-8'))
print('--- opf metadata ---')
print(z.read('OEBPS/content.opf').decode('utf-8')[:1800])
print('--- parse all xml/xhtml ---')
for n in z.namelist():
    if n.endswith(('.xhtml', '.opf', '.ncx', '.xml')):
        try:
            ET.fromstring(z.read(n))
            print('OK  ', n)
        except Exception as e:
            print('FAIL', n, e)
